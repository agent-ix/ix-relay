-- KEYS: recipient inbox and in-flight list.
-- ARGV: original receipt ID, exact attempt ID, current encoded M14 binding.
local now = now_ms('')
for _, row in ipairs(redis.call('LRANGE', KEYS[2], 0, -1)) do
    local _, _, _, entry = parse(row)
    if entry then
        local metadata = receipt_metadata(entry)
        if metadata and metadata.original == ARGV[1] and metadata.attempt == ARGV[2] then
            return metadata.registration_binding == ARGV[3]
                and recovery_current(metadata, now, KEYS[1]) and 1 or 0
        end
    end
end
return 0
