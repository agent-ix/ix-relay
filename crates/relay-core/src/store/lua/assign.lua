-- First two keys and first six arguments use the ordinary single-recipient send.
-- KEYS 3 and 4 are the registrations and operator pauses.
local target, lane, raw, expected, claim, proof = ARGV[6], ARGV[7], ARGV[8], ARGV[9], ARGV[10], ARGV[11]
local key, spellings = ARGV[12], cjson.decode(ARGV[13])
if redis.call('HGET', KEYS[3], target) ~= proof then return {-3, lane} end
local registrations = redis.call('HGETALL', KEYS[3])
for i = 1, #registrations, 2 do
    if registrations[i] ~= target then
        local ok, reg = pcall(cjson.decode, registrations[i+1])
        if ok and type(reg) == 'table' and type(reg.place) == 'table'
                and type(reg.place.herdr_ids) == 'table' then
            local address = reg.machine .. ':' .. reg.place.workspace .. ':' .. reg.place.tab
            if lane_key(address, spellings) == key then return {-3, lane} end
        end
    end
end
local pauses = redis.call('HGETALL', KEYS[4])
for i = 1, #pauses, 2 do
    if lane_key(pauses[i], spellings) == key then
        local until_ms = cjson.decode(pauses[i+1]).until_ms
        if not until_ms or until_ms == cjson.null or until_ms > now_ms('') then return {-4, lane} end
    end
end
return write_scope(lane, raw, expected, key, spellings, claim, enqueue)
