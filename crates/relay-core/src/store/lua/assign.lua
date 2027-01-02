-- First two keys and first five arguments belong to the chosen assignment path.
-- KEYS 3 and 4 are the registrations and operator pauses.
local target, lane, raw, expected, claim, proof = ARGV[6], ARGV[7], ARGV[8], ARGV[9], ARGV[10], ARGV[11]
local key, spellings = ARGV[12], cjson.decode(ARGV[13])
if not machine_cut_valid(KEYS[3], proof) then return {-3, lane} end
local pauses = redis.call('HGETALL', KEYS[4])
for i = 1, #pauses, 2 do
    if lane_key(pauses[i], spellings) == key then
        local until_ms = cjson.decode(pauses[i+1]).until_ms
        if not until_ms or until_ms == cjson.null or until_ms > now_ms('') then return {-4, lane} end
    end
end
