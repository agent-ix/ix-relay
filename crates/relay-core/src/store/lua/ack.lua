-- KEYS: inflight, M19 route-attempt hash
-- ARGV: batch id, popper letter, optional delivery evidence, route update count,
--       (field, expected JSON, next JSON) triples, then the two receipt keys
-- Deletes the rows of exactly that batch, popped by that popper (an id that another
-- consumer's batch holds is not touched). Returns how many it deleted, or -1 when
-- the in-flight key is of the wrong type (nothing is changed then).
if not readable(KEYS[1], 'list') or not receipt_ready() then return -1 end
local target = tonumber(ARGV[1])
local now = now_ms('')
local rows = {}
for _, row in ipairs(redis.call('LRANGE', KEYS[1], 0, -1)) do
    local id, who, deadline, entry = parse(row)
    if id == target and who == ARGV[2] then rows[#rows + 1] = {row, entry} end
end
if #rows == 0 then return 0 end
local count = tonumber(ARGV[4]) or 0
local updates = {}
if count > 0 then
    if not readable(KEYS[2], 'hash') then return -1 end
    for i = 1, count do
        local base = 5 + (i - 1) * 3
        local field, expected, next = ARGV[base], ARGV[base + 1], ARGV[base + 2]
        if redis.call('HGET', KEYS[2], field) ~= expected then return -1 end
        updates[#updates + 1] = {field, next}
    end
end
for _, matched in ipairs(rows) do
    local row, entry = matched[1], matched[2]
    if ARGV[3] ~= '' then
        local observed
        entry, observed = receipt_observe(entry, now, ARGV[3])
        if observed then receipt_finish(entry, now, false) end
    end
    receipt_append(entry, 'acknowledged', now)
    receipt_finish(entry, now, true)
    redis.call('LREM', KEYS[1], 1, row)
end
for _, update in ipairs(updates) do redis.call('HSET', KEYS[2], update[1], update[2]) end
local removed = #rows
return removed
