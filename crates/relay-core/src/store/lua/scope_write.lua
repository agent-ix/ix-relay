-- The last four keys are coordination events, scope, move-defect and version hashes.
-- A clear keeps a tombstone revision. A direct set always invalidates delivery claims.
local function write_scope(lane, raw, expected, key, spellings, claim, enqueue, observed, epoch_mode, epoch_record)
    local scopes, moves, versions = KEYS[#KEYS-2], KEYS[#KEYS-1], KEYS[#KEYS]
    local version = redis.call('HGET', versions, key) or '0'
    local held = redis.call('HGET', scopes, lane)
    local claim_key = 'claim:' .. key
    if claim and held and (version == expected or tonumber(version) == tonumber(expected) + 1)
            and redis.call('HGET', versions, claim_key) == claim then
        return {1, held}
    end
    if version ~= expected or tonumber(version) >= 9007199254740991 then return {-1, lane} end
    if raw == '' then
        if not held then return {0, ''} end
        redis.call('HINCRBY', versions, key, 1)
        redis.call('HDEL', versions, claim_key, 'epoch:' .. key)
        redis.call('HDEL', scopes, lane)
        invalidate(KEYS[#KEYS-3], 'scope', lane, '', 'clear', string.format('%d', tonumber(version) + 1))
        return {1, ''}
    end

    local wanted = {}
    for _, ref in ipairs(cjson.decode(raw).refs) do
        if ref.kind == 'ticket' then wanted[string.upper(ref.id)] = true end
    end
    -- A legacy shared reservation may be retained but never acquired by another writer.
    if held and not claim then
        for _, ref in ipairs(cjson.decode(held).refs) do
            if ref.kind == 'ticket' then wanted[string.upper(ref.id)] = nil end
        end
    end
    local all = redis.call('HGETALL', scopes)
    for i = 1, #all, 2 do
        local current = cjson.decode(all[i+1]).refs
        -- ix-board expands projects and parent tickets. A change to another
        -- lane's refs can overlap even without an exact ticket ID match.
        if observed then
            local seen = observed[all[i]]
            if not seen or #seen ~= #current then return {-1, lane} end
            for j, ref in ipairs(current) do
                if seen[j][1] ~= ref.kind or seen[j][2] ~= ref.id then return {-1, lane} end
            end
            observed[all[i]] = nil
        end
        if all[i] ~= lane then
            if lane_key(all[i], spellings) == key then return {-1, lane} end
            for _, ref in ipairs(current) do
                if ref.kind == 'ticket' and wanted[string.upper(ref.id)] then
                    return {-2, ref.id .. ' held by ' .. all[i]}
                end
            end
        end
    end
    if observed and next(observed) then return {-1, lane} end
    local settled = {}
    local defects = redis.call('HGETALL', moves)
    for i = 1, #defects, 2 do
        local ok, defect = pcall(cjson.decode, defects[i+1])
        if ok and type(defect) == 'table' and defect.to == lane then
            table.insert(settled, defects[i])
        end
    end

    -- Redis scripts do not roll back on error. Validate all write targets and
    -- compute the mutation before invoking the ordinary receipt transport.
    if enqueue then
        local result = enqueue()
        if result ~= 1 then return result end
    end
    redis.call('HINCRBY', versions, key, 1)
    if epoch_mode == 'write' then redis.call('HSET', versions, 'epoch:' .. key, epoch_record)
    elseif not observed then redis.call('HDEL', versions, 'epoch:' .. key) end
    if claim then redis.call('HSET', versions, claim_key, claim)
    else redis.call('HDEL', versions, claim_key) end
    redis.call('HSET', scopes, lane, raw)
    for _, key in ipairs(settled) do redis.call('HDEL', moves, key) end
    invalidate(KEYS[#KEYS-3], 'scope', lane, '', 'set', string.format('%d', tonumber(version) + 1))
    return {1, raw}
end
