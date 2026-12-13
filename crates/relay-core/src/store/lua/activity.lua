-- One hook activity event, written in one request.
-- KEYS[1] activity stream, KEYS[2] coordination stream
-- ARGV[1] lane address (verified by the caller), ARGV[2] kind, ARGV[3] event
-- object (JSON, at least one field), ARGV[4] last-activity key stem,
-- ARGV[5] max events, ARGV[6] max age ms, ARGV[7] last-activity TTL seconds,
-- ARGV[8] capture time ms of a spooled event (empty: now), ARGV[9] spool progress key
-- (empty: not spooled), ARGV[10] coordination subject (empty: omit).
local written_ms = now_ms('')
local ms = ARGV[8] ~= '' and tonumber(ARGV[8]) or written_ms
local last = ARGV[4] .. ARGV[1]
if not readable(KEYS[1], 'stream') or not readable(last, 'hash') then
    return redis.error_reply('WRONGTYPE activity stream or last record')
end
local appended = false
if ARGV[9] ~= '' then
    local progress = redis.call('GET', ARGV[9])
    if progress == 'complete' then return 1 end
    if progress then
        local captured = string.match(progress, '^appended:(%-?%d+)$')
        if not captured then return redis.error_reply('invalid activity spool progress') end
        ms = tonumber(captured)
        appended = true
    end
end
local event = '{"addr":' .. cjson.encode(ARGV[1]) .. ',"server_ms":' .. string.format('%d', ms)
  .. ',' .. string.sub(ARGV[3], 2)
if not appended then
    redis.call('XADD', KEYS[1], 'MAXLEN', '=', ARGV[5], '*', 'event', event)
    -- Resume after this append if the later last-record work fails. Redis scripts
    -- do not roll back their earlier writes on a runtime error.
    if ARGV[9] ~= '' then
        redis.call('SET', ARGV[9], 'appended:' .. string.format('%d', ms), 'EX', ARGV[7])
    end
end
local floor = math.max(0, written_ms - tonumber(ARGV[6]))
redis.call('XTRIM', KEYS[1], 'MINID', '=', string.format('%d', floor) .. '-0')
for _, field in ipairs({'kind:' .. ARGV[2], 'any'}) do
    local previous = redis.call('HGET', last, field)
    local ok, value = pcall(cjson.decode, previous or '')
    local prior = ok and type(value) == 'table' and tonumber(value.server_ms) or nil
    if not prior or prior <= ms then
        redis.call('HSET', last, field, event)
    end
end
redis.call('EXPIRE', last, ARGV[7])
if ARGV[10] ~= '' then
    invalidate(KEYS[2], 'activity', ARGV[1], '', ARGV[10], '', ms)
end
-- Mark completion only after the event and the last record succeeded.
if ARGV[9] ~= '' then redis.call('SET', ARGV[9], 'complete', 'EX', ARGV[7]) end
return 1
