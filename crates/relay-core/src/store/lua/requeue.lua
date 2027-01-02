-- KEYS: inflight, inbox, log, M19 route-attempt hash
-- ARGV: batch id, lead name, log cap, popper letter, requeue reason, route update count,
--       (field, expected JSON, next JSON) triples, then the two receipt keys
-- Moves the rows of exactly that batch, popped by that popper, back to the front of the inbox in their
-- original order, preserving redelivery counts for certain non-delivery and incrementing them
-- when the receiver disappeared, and wakes a
-- watcher on the log. Returns how many it moved, or -1 when a key is of the wrong
-- type (nothing is changed then).
if not (readable(KEYS[1], 'list') and readable(KEYS[2], 'list') and readable(KEYS[3], 'stream')) or not receipt_ready() then
    return -1
end
local target = tonumber(ARGV[1])
local now = now_ms('')
local back, rows, entries = {}, {}, {}
for _, row in ipairs(redis.call('LRANGE', KEYS[1], 0, -1)) do
    local id, who, deadline, entry = parse(row)
    if id == target and who == ARGV[4] then
        local core, n = split_count(entry)
        back[#back + 1] = core .. string.rep(' ', n + (ARGV[5] == 'receiver_gone' and 1 or 0))
        rows[#rows + 1] = row
        entries[#entries + 1] = entry
    end
end
if #back == 0 then return 0 end
local count = tonumber(ARGV[6]) or 0
local updates = {}
if count > 0 then
    if not readable(KEYS[4], 'hash') then return -1 end
    for i = 1, count do
        local base = 7 + (i - 1) * 3
        local field, expected, next = ARGV[base], ARGV[base + 1], ARGV[base + 2]
        if redis.call('HGET', KEYS[4], field) ~= expected then return -1 end
        updates[#updates + 1] = {field, next}
    end
end
for _, entry in ipairs(entries) do
    receipt_append(entry, 'requeued', now, nil, ARGV[5])
    receipt_finish(entry, now, false)
end
for i = #back, 1, -1 do redis.call('LPUSH', KEYS[2], back[i]) end
redis.call('XADD', KEYS[3], 'MAXLEN', '~', ARGV[3], '*', 'requeued', ARGV[2])
for _, row in ipairs(rows) do redis.call('LREM', KEYS[1], 1, row) end
for _, update in ipairs(updates) do redis.call('HSET', KEYS[4], update[1], update[2]) end
return #back
