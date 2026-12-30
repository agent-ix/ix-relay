-- An idle-only reminder may have sat in the queue or been requeued during a
-- turn. Drop it before delivery if activity/identity changed or evidence expired.
local function scoped_recovery(metadata)
    local recovery = metadata and metadata.recovery
    if type(recovery) == 'table' and type(recovery.route) == 'table' then
        return recovery.route
    end
end

local function current_recovery(meta, now, inbox)
    local f = meta.recovery
    local keys = f.keys
    if now >= f.until_ms or inbox ~= f.inbox
        or (redis.call('HGET', keys[3], f.key) or '0') ~= f.rev
        or redis.call('HGET', keys[4], 'revision') ~= f.program_revision
        or (redis.call('GET', keys[5]) or 'null') ~= 'null'
        or redis.sha1hex(redis.call('HGET', keys[6], 'any') or '') ~= f.activity then return false end
    local route = f.route
    if route then
        if type(route.ordinary_inbox) ~= 'string' or type(route.ordinary_inflight) ~= 'string'
            or redis.call('GET', route.ready) ~= route.owner then return false end
        local lease = redis.call('GET', route.lease)
        if not lease then return false end
        local record = cjson.decode(lease)
        if type(record) ~= 'table' or type(record.scoped) ~= 'table'
            or record.scoped.id ~= route.lease_id then return false end
    end
    local registration = cjson.decode(redis.call('HGET', keys[1], meta.recipient))
    local function same_lane(label)
        local folded = string.gsub(label, '[\194-\244][\128-\191]*', f.folds)
        return string.lower(folded) == f.key
    end
    local registrations = redis.call('HGETALL', keys[1])
    for i = 1, #registrations, 2 do
        if registrations[i] ~= meta.recipient then
            local reg = cjson.decode(registrations[i+1])
            if type(reg.place) == 'table' and type(reg.place.herdr_ids) == 'table'
                and same_lane(reg.machine .. ':' .. reg.place.workspace .. ':' .. reg.place.tab) then
                return false
            end
        end
    end
    local changes = redis.call('XRANGE', f.events, string.format('%d-0', f.observed), '+', 'COUNT', 129)
    if #changes > 128 then return false end
    for _, event in ipairs(changes) do
        local fields = event[2]
        for i = 1, #fields, 2 do
            if fields[i] == 'binding' and cjson.decode(fields[i+1]).session == f.session then return false end
        end
    end
    local place = registration.place
    local ids = place.herdr_ids
    if registration.herdr_pane ~= f.pane or registration.session_id ~= f.session
        or ids.pane ~= f.pane or ids.session_id ~= f.session
        or ids.verified_at_ms > now or now-ids.verified_at_ms > 90000
        or registration.machine .. ':' .. place.workspace .. ':' .. place.tab ~= f.address then return false end
    local pauses = redis.call('HGETALL', keys[2])
    for i = 1, #pauses, 2 do
        if same_lane(pauses[i]) then
            local until_ms = cjson.decode(pauses[i+1]).until_ms
            if not until_ms or until_ms == cjson.null or until_ms > now then return false end
        end
    end
    return true
end

local function recovery_current(metadata, now, inbox)
    local ok, current = pcall(current_recovery, metadata, now, inbox)
    return ok and current
end

local function expired_recovery(entry, metadata, now)
    if not metadata or not metadata.recovery then return false end
    if recovery_current(metadata, now, KEYS[1]) then return false end
    receipt_append(entry, 'removed', now, nil, 'stale_recovery')
    return true
end
