-- KEYS: publication fences, recipient inboxes, ordinary message log,
--       native-reply idempotency hash.
-- ARGV: fence count, recipient count, fence kind/field/expected triples, message, log cap,
--       optional clock override, recipient names, receipt stream, receipt metadata,
--       optional native-reply idempotency field.
local fences, recipients = tonumber(ARGV[1]), tonumber(ARGV[2])
local native_once = ARGV[#ARGV - 2] == 'ixrelay-native-reply-v1'
local bindings = cjson.decode(native_once and ARGV[#ARGV - 4] or ARGV[#ARGV - 2])
local reply_id = native_once and ARGV[#ARGV - 3] or nil
local reply_key = KEYS[fences + recipients + 2]
local offset = fences * 3
if native_once and reply_id ~= '' then
    if not readable(reply_key, 'hash') then
        return redis.error_reply('native reply idempotency key has wrong type')
    end
    if redis.call('HEXISTS', reply_key, reply_id) == 1 then
        local prior_raw = redis.call('HGET', reply_key, reply_id .. ':recipient-binding')
        local prior_ok, prior = pcall(cjson.decode, prior_raw or '')
        local recipient = ARGV[offset + 6]
        local current_ok, current = pcall(cjson.decode, bindings[recipient] or '')
        if not prior_ok or type(prior) ~= 'table' or not current_ok or type(current) ~= 'table'
            or prior.queue ~= current.queue
            or prior.address ~= current.address
            or cjson.encode(prior.identity) ~= cjson.encode(current.identity)
            or cjson.encode(prior.native) ~= cjson.encode(current.native) then
            return 0
        end
        return 2
    end
end
for i = 1, fences do
    local base = (i - 1) * 3 + 3
    local actual
    if ARGV[base] == 'hget' then
        actual = redis.call('HGET', KEYS[i], ARGV[base + 1])
    elseif ARGV[base] == 'habsent' then
        if redis.call('HEXISTS', KEYS[i], ARGV[base + 1]) ~= 0 then return 0 end
        actual = ''
    elseif ARGV[base] == 'before' then
        local time = redis.call('TIME')
        local current = time[1] .. string.format('%03d', math.floor(tonumber(time[2]) / 1000))
        local until_ms = ARGV[base + 2]
        if #current > #until_ms or (#current == #until_ms and current >= until_ms) then return 0 end
        actual = until_ms
    elseif ARGV[base] == 'since' then
        local time = redis.call('TIME')
        local current = time[1] .. string.format('%03d', math.floor(tonumber(time[2]) / 1000))
        local since_ms = ARGV[base + 2]
        if #current < #since_ms or (#current == #since_ms and current < since_ms) then return 0 end
        actual = since_ms
    else
        return redis.error_reply('publication fence has unknown kind')
    end
    if actual ~= ARGV[base + 2] then return 0 end
end
for i = fences + 1, fences + recipients do
    if not readable(KEYS[i], 'list') then return redis.error_reply('inbox has wrong type') end
end
local log = KEYS[fences + recipients + 1]
if not readable(log, 'stream') or not receipt_ready() then
    return redis.error_reply('message or receipt history has wrong type')
end
for i = 1, recipients do
    if not bindings[ARGV[offset + 5 + i]] then return redis.error_reply('owning recipient binding unavailable') end
end
local now = now_ms(ARGV[offset + 5])
local entry = ARGV[offset + 3]
local id = redis.call('XADD', log, 'MAXLEN', '~', ARGV[offset + 4], '*', 'msg', entry)
for i = 1, recipients do
    local recipient = ARGV[offset + 5 + i]
    local binding = bindings[recipient]
    local marked = receipt_enqueue(entry, id .. '/' .. i, now, recipient, binding)
    redis.call('RPUSH', KEYS[fences + i], marked)
end
if native_once and reply_id ~= '' then
    redis.call('HSET', reply_key, reply_id, id)
    redis.call('HSET', reply_key, reply_id .. ':recipient-binding', bindings[ARGV[offset + 6]])
    redis.call('EXPIRE', reply_key, 604800)
end
return 1
