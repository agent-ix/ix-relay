-- Invalidation hints only. A broken optional stream must not break the
-- authoritative operation or induce a retry of an already committed change.
local function invalidate(stream, kind, lane, program, subject, revision, captured)
    local t = redis.call('TIME')
    local now = tonumber(t[1]) * 1000 + math.floor(tonumber(t[2]) / 1000)
    local id = redis.pcall('XADD', stream, 'MAXLEN', '=', 4096, '*',
        'v', '1', 'source', 'ix-relay', 'kind', kind, 'lane', lane, 'program', program,
        'subject', subject, 'revision', revision or '', 'at_ms', string.format('%d', captured or now),
        'observed_ms', string.format('%d', now))
    if type(id) == 'string' then
        local floor = string.format('%d', math.max(0, now - 86400000)) .. '-0'
        redis.pcall('XTRIM', stream, 'MINID', '=', floor)
        redis.pcall('EXPIRE', stream, 86400)
    end
end
