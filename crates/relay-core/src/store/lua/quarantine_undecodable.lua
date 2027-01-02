-- KEYS: recipient in-flight list, dead-letter list.
-- ARGV: batch id, popper letter, dead-letter cap, raw entries, receipt keys.
if not (readable(KEYS[1], 'list') and readable(KEYS[2], 'list')) or not receipt_ready() then
    return redis.error_reply('undecodable quarantine keys are unavailable')
end
local target, now = tonumber(ARGV[1]), now_ms('')
local wanted = {}
for i = 5, 4 + tonumber(ARGV[4]) do
    local entry = ARGV[i]
    wanted[entry] = (wanted[entry] or 0) + 1
end
local rows, moved = {}, {}
for _, row in ipairs(redis.call('LRANGE', KEYS[1], 0, -1)) do
    local id, who, _, entry = parse(row)
    if id == target and who == ARGV[2] and wanted[entry] and wanted[entry] > 0 then
        wanted[entry] = wanted[entry] - 1
        local metadata = receipt_metadata(entry)
        if metadata then
            receipt_append(entry, 'dead_lettered', now, nil, 'undecodable')
            receipt_store_m22_retained(entry, 'undecodable', now)
            receipt_finish(entry, now, false)
        else
            receipt_gap(now)
        end
        rows[#rows + 1] = row
        moved[#moved + 1] = entry
    end
end
for _, entry in ipairs(moved) do redis.call('RPUSH', KEYS[2], entry) end
if #moved > 0 then
    retain_dead_letters(KEYS[2])
    for _, row in ipairs(rows) do redis.call('LREM', KEYS[1], 1, row) end
end
return #moved
