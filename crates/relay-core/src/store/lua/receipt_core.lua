-- Receipt keys are the final two ARGV values of an instrumented script.
local receipt_stream, receipt_meta = ARGV[#ARGV - 1], ARGV[#ARGV]

receipt_ready = function()
    return readable(receipt_stream, 'stream') and readable(receipt_meta, 'hash')
end
receipt_gap = function(now, since)
    local first = tonumber(redis.call('HGET', receipt_meta, 'gap_start'))
    local last = tonumber(redis.call('HGET', receipt_meta, 'gap_end'))
    local floor = math.max(now - 604800000,
        tonumber(redis.call('HGET', receipt_meta, 'evicted_through_ms') or '0') + 1)
    -- Expired failures must not bridge the healthy interval to a later failure.
    -- Retained aggregates stay conservative for older installed writers.
    if last and last < floor then first, last = nil, nil end
    local begin = math.min(since or now, now)
    redis.call('HSET', receipt_meta, 'gap_start', math.min(first or begin, begin),
        'gap_end', math.max(last or now, now))
end

-- Appends one receipt event from explicit fields (`f`).
receipt_emit = function(f)
    local now, outcome = f.now, f.outcome
    redis.call('HSETNX', receipt_meta, 'instrumentation_start_ms', now)
    local attempt = f.attempt or cjson.null
    local event_id = f.original .. '/' .. f.idpart .. '/' .. outcome
    if redis.call('HEXISTS', receipt_meta, 'event:' .. event_id) == 1 then return false end
    local event = {
        event_id = event_id,
        original_id = f.original, attempt_id = attempt, outcome = outcome,
        sender = f.sender, target = f.target,
        event_time_ms = outcome == 'delivered' and cjson.null or now,
        observed_at_ms = now, evidence = f.evidence or cjson.null,
        reason = f.reason or cjson.null,
    }
    local cursor = redis.call('XADD', receipt_stream, '*', 'event', cjson.encode(event))
    redis.call('HSET', receipt_meta, 'event:' .. event_id, cursor, 'last_cursor', cursor)
    local count = redis.call('XLEN', receipt_stream)
    if count > 10000 then
        local evicted = redis.call('XRANGE', receipt_stream, '-', '+', 'COUNT', count - 10000)
        for _, row in ipairs(evicted) do
            local valid, old = pcall(cjson.decode, row[2][2])
            if not valid or type(old) ~= 'table' or type(old.observed_at_ms) ~= 'number'
                or type(old.event_id) ~= 'string' then
                receipt_gap(now)
                old = {observed_at_ms = now}
            else
                redis.call('HDEL', receipt_meta, 'event:' .. old.event_id)
            end
            local boundary = tonumber(redis.call('HGET', receipt_meta, 'evicted_through_ms'))
            redis.call('HSET', receipt_meta, 'evicted_through_ms',
                math.max(boundary or old.observed_at_ms, old.observed_at_ms),
                'evicted_through_cursor', row[1])
        end
        redis.call('XTRIM', receipt_stream, 'MAXLEN', 10000)
    end
    return true
end

-- Preserve M22's original report-first reason and clock independently of the
-- bounded, content-free receipt stream.
receipt_store_m22_retained = function(entry, reason, now)
    if not receipt_ready() then return false end
    local metadata = receipt_metadata(entry)
    local valid, message = pcall(cjson.decode, entry)
    if not metadata or not valid or type(message) ~= 'table' then return false end
    local record = {
        event_type = 'E104 message.dead_lettered',
        original_id = metadata.original,
        sender = message.from,
        recipient = metadata.recipient,
        reason = reason,
        retained_at_ms = now,
    }
    redis.call('HSETNX', receipt_meta, 'm22:retained:' .. metadata.original, cjson.encode(record))
    return true
end

