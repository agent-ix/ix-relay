-- KEYS: publication fences, recipient inboxes, ordinary message log,
--       native-reply idempotency hash.
-- ARGV: fence count, recipient count, expected publications, message, log cap,
--       optional clock override, recipient names, receipt stream, receipt metadata,
--       optional native-reply idempotency field.
local fences, recipients = tonumber(ARGV[1]), tonumber(ARGV[2])
local native_once = ARGV[#ARGV - 2] == 'ixrelay-native-reply-v1'
local reply_id = native_once and ARGV[#ARGV - 3] or nil
local reply_key = KEYS[fences + recipients + 2]
if native_once and reply_id ~= '' then
    if not readable(reply_key, 'hash') then
        return redis.error_reply('native reply idempotency key has wrong type')
    end
    if redis.call('HEXISTS', reply_key, reply_id) == 1 then return 2 end
end
for i = 1, fences do
    if redis.call('GET', KEYS[i]) ~= ARGV[i + 2] then return 0 end
end
for i = fences + 1, fences + recipients do
    if not readable(KEYS[i], 'list') then return redis.error_reply('inbox has wrong type') end
end
local log = KEYS[fences + recipients + 1]
if not readable(log, 'stream') or not receipt_ready() then
    return redis.error_reply('message or receipt history has wrong type')
end
local now = now_ms(ARGV[fences + 5])
local entry = ARGV[fences + 3]
local id = redis.call('XADD', log, 'MAXLEN', '~', ARGV[fences + 4], '*', 'msg', entry)
for i = 1, recipients do
    local marked = receipt_enqueue(entry, id .. '/' .. i, now, ARGV[fences + 5 + i])
    redis.call('RPUSH', KEYS[fences + i], marked)
end
if native_once and reply_id ~= '' then
    redis.call('HSET', reply_key, reply_id, id)
    redis.call('EXPIRE', reply_key, 604800)
end
return 1
