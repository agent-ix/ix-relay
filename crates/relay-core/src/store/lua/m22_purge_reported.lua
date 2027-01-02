-- Purge one exact M22 dead letter only after its durable report marker exists.
-- KEYS: destination dead-letter list, receipt metadata.
-- ARGV: exact entry bytes, receipt original ID, now ms, P12 age ms, count threshold,
--       typed tombstone JSON, sender, recipient, receipt keys.
if not (readable(KEYS[1], 'list') and readable(KEYS[2], 'hash')) or not receipt_ready() then
    return redis.error_reply('M22 retention keys are unavailable')
end
local marker_key = 'm22:report:' .. ARGV[2]
local marker_raw = redis.call('HGET', KEYS[2], marker_key)
if not marker_raw then return 0 end
local marker_ok, marker = pcall(cjson.decode, marker_raw)
if not marker_ok or type(marker) ~= 'table' or type(marker.retained_at_ms) ~= 'number'
    or (marker.state ~= 'reported' and marker.state ~= 'sender_unreachable') then return 0 end
local now, retained = tonumber(ARGV[3]), marker.retained_at_ms
local due_age = now >= retained + tonumber(ARGV[4])
local over_count = redis.call('LLEN', KEYS[1]) > tonumber(ARGV[5])
-- P12 retains both every row younger than 30 days and at least the newest
-- DEAD_LETTER_CAP rows. Purge only when both boundaries have been crossed.
if not due_age or not over_count then return 0 end
local tombstone_ok, tombstone = pcall(cjson.decode, ARGV[6])
if not tombstone_ok or type(tombstone) ~= 'table' then
    return redis.error_reply('M22 tombstone encoding is invalid')
end
local removed = redis.call('LREM', KEYS[1], 1, ARGV[1])
if removed ~= 1 then return 0 end
tombstone.retained_at_ms = retained
tombstone.purged_at_ms = now
redis.call('HSET', KEYS[2], 'm22:tombstone:' .. ARGV[2], cjson.encode(tombstone))
receipt_emit({ original = ARGV[2], now = now, outcome = 'removed', sender = ARGV[7],
    target = ARGV[8], reason = 'retention_expired', idpart = 'm22-retention' })
return 1
