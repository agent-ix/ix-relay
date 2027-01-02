-- KEYS: inflight, dead letters, M19 route-attempt hash
-- ARGV: batch id, dead letter cap, popper letter, reason, route update count,
--       (field, expected JSON, next JSON) triples, then the two receipt keys
-- Moves the rows of exactly that batch, popped by that popper (a batch of another
-- consumer that holds the id is not touched), from the in-flight list to the dead-letter
-- list, entries as they were (without their redelivery spaces), and trims the
-- dead-letter list to its cap. For a consumer that knows the batch will never be
-- delivered (the user denied it). Returns how many it moved, or -1 when a key is
-- of the wrong type (nothing is changed then).
if not (readable(KEYS[1], 'list') and readable(KEYS[2], 'list')) or not receipt_ready() then return -1 end
local target = tonumber(ARGV[1])
local now = now_ms('')
local buried, rows, entries = {}, {}, {}
for _, row in ipairs(redis.call('LRANGE', KEYS[1], 0, -1)) do
    local id, who, deadline, entry = parse(row)
    if id == target and who == ARGV[3] then
        local core = split_count(entry)
        buried[#buried + 1] = core
        rows[#rows + 1] = row
        entries[#entries + 1] = entry
    end
end
if #buried == 0 then return 0 end
local count = tonumber(ARGV[5]) or 0
local updates = {}
if count > 0 then
    if not readable(KEYS[3], 'hash') then return -1 end
    for i = 1, count do
        local base = 6 + (i - 1) * 3
        local field, expected, next = ARGV[base], ARGV[base + 1], ARGV[base + 2]
        if redis.call('HGET', KEYS[3], field) ~= expected then return -1 end
        updates[#updates + 1] = {field, next}
    end
end
for _, entry in ipairs(entries) do
    receipt_append(entry, 'dead_lettered', now, nil, ARGV[4])
    receipt_store_m22_retained(entry, ARGV[4], now)
    receipt_finish(entry, now, false)
end
for _, entry in ipairs(buried) do redis.call('RPUSH', KEYS[2], entry) end
retain_dead_letters(KEYS[2])
for _, row in ipairs(rows) do redis.call('LREM', KEYS[1], 1, row) end
for _, update in ipairs(updates) do redis.call('HSET', KEYS[3], update[1], update[2]) end
return #buried
