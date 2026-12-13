-- The last three keys are the scope, move-defect and version hashes.
-- A clear keeps a tombstone revision. A direct set always invalidates delivery claims.
local function write_scope(lane, raw, expected, key, spellings, claim, enqueue)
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
        redis.call('HDEL', versions, claim_key)
        redis.call('HDEL', scopes, lane)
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
        if all[i] ~= lane then
            if lane_key(all[i], spellings) == key then return {-1, lane} end
            for _, ref in ipairs(cjson.decode(all[i+1]).refs) do
                if ref.kind == 'ticket' and wanted[string.upper(ref.id)] then
                    return {-2, ref.id .. ' held by ' .. all[i]}
                end
            end
        end
    end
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
    if claim then redis.call('HSET', versions, claim_key, claim)
    else redis.call('HDEL', versions, claim_key) end
    redis.call('HSET', scopes, lane, raw)
    for _, key in ipairs(settled) do redis.call('HDEL', moves, key) end
    return {1, raw}
end
