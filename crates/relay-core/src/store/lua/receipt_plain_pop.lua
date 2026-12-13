-- KEYS: inbox. ARGV: max count, receipt keys.
if not readable(KEYS[1], 'list') or not receipt_ready() then
    return redis.error_reply('inbox or receipt history has wrong type')
end
local now = now_ms('')
local entries = redis.call('LRANGE', KEYS[1], 0, tonumber(ARGV[1]) - 1)
local taken = {}
for _, entry in ipairs(entries) do
    local metadata = receipt_metadata(entry)
    if not expired_recovery(entry, metadata, now) then
        local i = #taken+1
        taken[i] = entry
        if metadata then
            metadata.attempt = 'plain/' .. redis.call('HINCRBY', receipt_meta, 'plain_sequence', 1)
            metadata.delivered = nil
            taken[i] = receipt_entry(entry, metadata)
            -- The recipient took it: Delivered.
            receipt_observe(taken[i], now, 'inbox_read')
            receipt_append(taken[i], 'removed', now, nil, 'plain_inbox_pop')
        else
            receipt_gap(now)
        end
    end
end
if #entries > 0 then redis.call('LTRIM', KEYS[1], #entries, -1) end
return taken
