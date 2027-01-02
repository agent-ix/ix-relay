-- KEYS: inbox, inflight, dead letters, batch id counter
-- ARGV: max count, max bytes, weight slack, popper letter, lease ms, now override,
--       max redeliveries, dead letter cap, max in-flight batches, max in-flight bytes,
--       in-flight row overhead, forwarded notice bytes, native queue identity,
--       optional scoped Codex wake filter, M19 batch-index prefix, receipt stream,
--       receipt metadata
-- Returns {status, pending, batch id (0 for none), {entries}, {redelivery counts},
--          stuck, evicted}. Status 0 took what it returned (maybe nothing: an empty
-- inbox), 1 took nothing because the in-flight caps would be exceeded, -1 took
-- nothing because a key of this lead is of the wrong type.
-- The counter must be absent or an integer `INCR` accepts: checked before any write.
local function unreadable()
    if not (readable(KEYS[1], 'list') and readable(KEYS[2], 'list') and readable(KEYS[4], 'string')) then
        return true
    end
    local counter = redis.call('GET', KEYS[4])
    return counter and (#counter > 17 or string.find(counter, '%D')) and true or false
end
if unreadable() or not receipt_ready() then return { -1, 0, 0, {}, {}, 0, 0 } end
local now = now_ms(ARGV[6])
local reaped = reap(
    KEYS[1], KEYS[2], KEYS[3], now, tonumber(ARGV[7]), tonumber(ARGV[8]), ARGV[#ARGV - 2])
local stuck, evicted = reaped[3], reaped[4]

-- Nothing waiting: nothing to take and no cap to report.
if redis.call('LLEN', KEYS[1]) == 0 then return { 0, 0, 0, {}, {}, stuck, evicted } end

local batches, bytes, seen = 0, 0, {}
for _, row in ipairs(redis.call('LRANGE', KEYS[2], 0, -1)) do
    if not is_stuck(row, now, tonumber(ARGV[7])) then
        local id = parse(row)
        if not seen[id] then
            seen[id] = true
            batches = batches + 1
        end
        bytes = bytes + #row
    end
end
if batches + 1 > tonumber(ARGV[9]) then
    return { 1, redis.call('LLEN', KEYS[1]), 0, {}, {}, stuck, evicted }
end

local items = redis.call('LRANGE', KEYS[1], 0, tonumber(ARGV[1]) - 1)
local budget = tonumber(ARGV[2])
local slack = tonumber(ARGV[3])
local function count(s, pattern)
    local _, n = string.gsub(s, pattern, '')
    return n
end
local total, n, stored = 0, 0, 0
for i, v in ipairs(items) do
    local visible = receipt_without_metadata(v)
    local w = #visible + slack
        + 3 * count(visible, '\\n')
        + count(visible, '\\[rbf]')
        + 2 * count(visible, '[%z\1-\31\127]')
        + count(visible, '\194[\128-\159]')
        + count(visible, '\216\156')
        + (string.find(visible, ',"forwarded":true', 1, true) and tonumber(ARGV[12]) or 0)
    if i > 1 and total + w > budget then break end
    total = total + w
    stored = stored + #v + tonumber(ARGV[11])
    n = i
end
if n == 0 then return { 0, 0, 0, {}, {}, stuck, evicted } end
-- Like the first message of a batch, a single entry is always taken when nothing is
-- in flight, however large: the cap only ever holds back a pop behind other rows.
if bytes > 0 and bytes + stored > tonumber(ARGV[10]) then
    return { 1, redis.call('LLEN', KEYS[1]), 0, {}, {}, stuck, evicted }
end

-- Destination first (the in-flight rows), the source (the inbox) last.
local scoped = #ARGV == 17 and ARGV[14] == 'scoped_codex_wake'
local id = scoped and 0 or redis.call('INCR', KEYS[4])
local deadline = now + tonumber(ARGV[5])
local consumed = 0
local taken, counts = {}, {}
local function ordinary_pending(route)
    local inbox, inflight = route.ordinary_inbox, route.ordinary_inflight
    return not readable(inbox, 'list') or not readable(inflight, 'list')
        or redis.call('LLEN', inbox) > 0 or redis.call('LLEN', inflight) > 0
end
for i = 1, n do
    local _, c = split_count(items[i])
    local entry = items[i]
    local metadata = receipt_metadata(entry)
    local route = scoped and scoped_recovery(metadata)
    if scoped and not route then
        if metadata then receipt_append(entry, 'removed', now, nil, 'unexpected_scoped_message')
        else receipt_gap(now) end
    elseif not expired_recovery(entry, metadata, now) then
        -- An ordinary message can arrive after a scoped wake spent its one claim.
        -- Leave the eligible head in place until ordinary delivery settles.
        if route and ordinary_pending(route) then break end
        if id == 0 then id = redis.call('INCR', KEYS[4]) end
        if metadata then
            metadata.attempt = 'claim/' .. ARGV[13] .. '/' .. tostring(id)
            metadata.delivered = nil
            entry = receipt_entry(entry, metadata)
            receipt_append(entry, 'attempt_started', now)
            if c > 0 then receipt_append(entry, 'redelivered', now, nil, 'lease_recovery') end
            receipt_pending(entry, now)
        else
            receipt_gap(now)
        end
        redis.call('RPUSH', KEYS[2], make_row(id, ARGV[4], deadline, entry))
        taken[#taken+1] = entry
        counts[#counts+1] = c
    end
    consumed = i
end
if consumed > 0 then redis.call('LTRIM', KEYS[1], consumed, -1) end
if #taken == 0 then id = 0 end
return { 0, redis.call('LLEN', KEYS[1]), id, taken, counts, stuck, evicted }
