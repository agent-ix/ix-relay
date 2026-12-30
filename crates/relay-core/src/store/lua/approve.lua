-- This assignment never sends ordinary mail. A fresh evaluation of the
-- resulting scope decides whether to continue, wake, wait or do nothing.
local program, spent_field = KEYS[1], ARGV[3]
if redis.call('HGET', program, 'revision') ~= ARGV[1]
    or redis.call('HGET', program, 'body') ~= ARGV[2]
    or redis.call('HGET', program, 'updated_at_ms') ~= ARGV[5] then return {-5, lane} end
local verified = cjson.decode(proof).place.herdr_ids.verified_at_ms
local now = now_ms('')
if verified > now or now - verified > 90000 then return {-3, lane} end
local pause = redis.call('GET', KEYS[2])
if pause and pause ~= 'null' then
    local until_ms = cjson.decode(pause).until_ms
    if not until_ms or until_ms == cjson.null or until_ms > now then return {-4, lane} end
end

-- Enqueue only admits an empty scoped inbox and in-flight list. Inspect their
-- single possible wake without depending on that consumer to remove expired rows.
local function pending_scoped_wake()
    local inbox, inflight = KEYS[7], KEYS[8]
    local queued = readable(inbox, 'list') and redis.call('LINDEX', inbox, 0)
    local row = readable(inflight, 'list') and redis.call('LINDEX', inflight, 0)
    if row then
        local _, _, deadline, entry = parse(row)
        if entry then
            local metadata = receipt_metadata(entry)
            if scoped_recovery(metadata)
                and (deadline > now or recovery_current(metadata, now, inbox)) then return true end
        end
    end
    local metadata = queued and receipt_metadata(queued)
    return scoped_recovery(metadata) and recovery_current(metadata, now, inbox)
end

-- Invoked only after scope revision, idempotency and competing ownership
-- checks have passed. A stale version or retry must not spend a ticket.
local function reserve()
    -- A queued or requeued reminder carries the old scope revision. Advancing
    -- it before acknowledgement would discard the wake but retain its claim.
    -- The program's scoped queue is separate from the ordinary session inbox.
    if redis.call('LLEN', KEYS[5]) > 0 or redis.call('LLEN', KEYS[6]) > 0
        or pending_scoped_wake() then
        return {-6, lane}
    end
    local proposed = cjson.decode(raw)
    local versions = KEYS[#KEYS]
    local epoch = cjson.decode(redis.call('HGET', versions, 'epoch:' .. key) or '{}')
    local next_rev = string.format('%d', tonumber(expected) + 1)
    local tickets = {}
    local held = redis.call('HGET', KEYS[#KEYS-2], lane)
    local start = 1
    if held then
        local prior = cjson.decode(held)
        local existing = epoch.revision == expected and epoch.set_at_ms == prior.set_at_ms and epoch.tickets or {}
        if (prior.description or cjson.null) ~= (proposed.description or cjson.null) then
            return {-5, lane}
        end
        for i, ref in ipairs(prior.refs) do
            if ref.kind ~= 'ticket' then return {-5, lane} end
            tickets[ref.id] = existing[ref.id] or prior.set_at_ms
            local next_ref = proposed.refs[i]
            if not next_ref or next_ref.id ~= ref.id or next_ref.kind ~= ref.kind
                or (next_ref.label or cjson.null) ~= (ref.label or cjson.null) then
                return {-5, lane}
            end
        end
        start = #prior.refs + 1
    end
    if start > #proposed.refs then return {-5, lane} end
    local spent = cjson.decode(redis.call('HGET', program, spent_field) or '{}')
    local approved = cjson.decode(ARGV[4])
    local index = 1
    for i = start, #proposed.refs do
        local ref = proposed.refs[i]
        while index <= #approved and approved[index] ~= ref.id do index = index + 1 end
        if ref.kind ~= 'ticket' or index > #approved or spent[ref.id] then return {-5, lane} end
        spent[ref.id] = true
        tickets[ref.id] = proposed.set_at_ms
        index = index + 1
    end
    local encoded = cjson.encode({revision=next_rev, set_at_ms=proposed.set_at_ms, tickets=tickets})
    local budget = cjson.decode(redis.call('HGET', versions, 'recover:' .. key) or '{}')
    local carried
    if held and budget.rev == expected then
        budget.rev = next_rev
        carried = cjson.encode(budget)
    end
    redis.call('HSET', program, spent_field, cjson.encode(spent))
    redis.call('HSET', versions, 'epoch:' .. key, encoded)
    if carried then redis.call('HSET', versions, 'recover:' .. key, carried) end
    return 1
end
return write_scope(lane, raw, expected, key, spellings, claim, reserve, cjson.decode(ARGV[14]))
