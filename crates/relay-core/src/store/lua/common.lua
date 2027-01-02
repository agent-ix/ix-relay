-- Shared by every in-flight script (see `store/inflight.rs`).
--
-- One in-flight row is one popped entry: `<batch id> <popper letter> <deadline ms> <entry>`,
-- the entry byte for byte after the third space. An entry that was redelivered n
-- times carries n trailing spaces (a stored `Message` is JSON and never ends in
-- one), so its count travels with it through the inbox, a requeue and a re-pop;
-- an identical fresh entry has none.
--
-- WRITE DISCIPLINE. Redis does not roll back what a script wrote before it
-- errored. So every script first checks the type of every key it may write
-- (`readable`) and refuses without writing anything, and then writes the
-- destination of each move before it deletes the source.

local receipt_ready, receipt_metadata, receipt_entry, receipt_gap, receipt_append
local receipt_pending, receipt_finish, receipt_enqueue, receipt_observe
local receipt_without_metadata, receipt_emit, receipt_store_m22_retained

local function now_ms(override)
    if override ~= '' then return tonumber(override) end
    local t = redis.call('TIME')
    return tonumber(t[1]) * 1000 + math.floor(tonumber(t[2]) / 1000)
end

local function parse(row)
    local id, who, deadline, from = string.match(row, '^(%d+) (%a) (%d+) ()')
    if not id then return nil end
    return tonumber(id), who, tonumber(deadline), string.sub(row, from)
end

local function make_row(id, who, deadline, entry)
    return string.format('%d %s %d ', id, who, deadline) .. entry
end

-- An entry without its redelivery spaces, and how many it had.
local function split_count(entry)
    local core = string.gsub(entry, ' +$', '')
    return core, #entry - #core
end

-- Whether a row is one the reap could not move: due, but out of redeliveries (or
-- unparseable) with a dead-letter key that cannot take it. Such rows are not
-- counted against the in-flight caps, or a broken dead-letter key would stop
-- every pop once enough of them piled up.
local function is_stuck(row, now, max_redeliveries)
    local id, who, deadline, entry = parse(row)
    if not id then return true end
    if deadline > now then return false end
    local _, n = split_count(entry)
    return n >= max_redeliveries
end

-- Whether `key` is absent or of type `want`.
local function readable(key, want)
    local kind = redis.call('TYPE', key)['ok']
    return kind == 'none' or kind == want
end

-- M19 latches possible-effect attempts in a private per-batch index. A batch
-- with one such attempt cannot be requeued by lease expiry alone.
local function route_may_still_act(prefix, batch)
    if prefix == '' then return true end
    local index = prefix .. tostring(batch)
    local kind = redis.call('TYPE', index)['ok']
    if kind == 'none' then return false end
    if kind ~= 'hash' then return true end
    for _, state in ipairs(redis.call('HVALS', index)) do
        if state == 'possible-effect' then return true end
    end
    return false
end

-- The machine owner supplies exact field bytes and decimal clock bounds.
-- This mechanism compares the read set; it selects no lifecycle policy.
local function machine_cut_valid(key, raw)
    if not readable(key, 'hash') then return false end
    local checks = cjson.decode(raw)
    if type(checks) ~= 'table' or #checks == 0 then return false end
    for _, item in ipairs(checks) do
        if item[1] ~= key then return false end
        local fence = item[2]
        local value = fence.value
        if fence.kind == 'hash_field_equals' then
            if redis.call('HGET', key, value.field) ~= value.value then return false end
        elseif fence.kind == 'hash_field_absent' then
            if redis.call('HEXISTS', key, value.field) ~= 0 then return false end
        elseif fence.kind == 'clock_before' or fence.kind == 'clock_not_before' then
            if type(value) ~= 'string' or not string.match(value, '^%d+$') then return false end
            local time = redis.call('TIME')
            local current = time[1] .. string.format('%03d', math.floor(tonumber(time[2]) / 1000))
            local less = #current < #value or (#current == #value and current < value)
            if fence.kind == 'clock_before' and not less then return false end
            if fence.kind == 'clock_not_before' and less then return false end
        else return false end
    end
    return true
end

-- M22 owns age/count purge after reporting. Keep every original until that owner acts.
local function retain_dead_letters(key)
    redis.call('PERSIST', key)
end

-- Returns every due row of `inflight` to the inbox, each on its own lease: a
-- redelivered message is marked, and may arrive after newer mail (a batch whose
-- lease is longer is not waited for).
--
-- Rows that ran out of redeliveries are dead-lettered, or, when the dead-letter
-- key cannot take them, counted as `stuck` and left where they are. Every other due row goes back to the front of
-- the inbox, marked one redelivery higher, unless an M19 route may still act.
--
-- Returns {requeued, dead-lettered, stuck, evicted dead letters}. The caller has
-- checked that `inbox` and `inflight` are lists.
local function reap(inbox, inflight, dead, now, max_redeliveries, dead_cap, route_index_prefix)
    local dead_ok = readable(dead, 'list')
    local back, buried, gone, stuck = {}, {}, {}, 0
    for _, row in ipairs(redis.call('LRANGE', inflight, 0, -1)) do
        local id, who, deadline, entry = parse(row)
        if id and deadline > now then
            -- still leased: left alone
        elseif not id then
            if dead_ok then
                buried[#buried + 1] = row
                gone[#gone + 1] = row
            else
                stuck = stuck + 1
            end
        else
            local core, n = split_count(entry)
            if route_may_still_act(route_index_prefix, id) then
                stuck = stuck + 1
            else
                local can_move = n < max_redeliveries or dead_ok
                if can_move then
                    receipt_append(entry, 'timed_out', now, nil, 'lease_expired')
                    receipt_finish(entry, now, true)
                end
                if n >= max_redeliveries then
                    if dead_ok then
                        receipt_append(entry, 'dead_lettered', now, nil, 'redelivery_limit')
                        receipt_store_m22_retained(entry, 'redelivery_limit', now)
                        buried[#buried + 1] = core
                        gone[#gone + 1] = row
                    else
                        stuck = stuck + 1
                    end
                else
                    receipt_append(entry, 'requeued', now, nil, 'lease_expired')
                    back[#back + 1] = core .. string.rep(' ', n + 1)
                    gone[#gone + 1] = row
                end
            end
        end
    end
    if #gone == 0 then return { 0, 0, stuck, 0 } end
    -- Destinations first, sources last.
    for _, entry in ipairs(buried) do redis.call('RPUSH', dead, entry) end
    for i = #back, 1, -1 do redis.call('LPUSH', inbox, back[i]) end
    for _, row in ipairs(gone) do redis.call('LREM', inflight, 1, row) end
    if #buried > 0 then
        retain_dead_letters(dead)
    end
    return { #back, #buried, stuck, 0 }
end
