-- KEYS: inbox, scope versions. ARGV: the lane's claim field.
-- Returns {claim, entry}: the lane's active assignment claim and the newest inbox entry
-- that carries its digest, or false. Message text cannot match: its quotes are escaped
-- in the stored JSON.
if not (readable(KEYS[1], 'list') and readable(KEYS[2], 'hash')) then
    return redis.error_reply('inbox or scope versions has wrong type')
end
local claim = redis.call('HGET', KEYS[2], ARGV[1])
local digest = claim and string.match(claim, '"digest":"(%x+)"')
if not digest then return false end
local member = '"digest":"' .. digest .. '"'
local entries = redis.call('LRANGE', KEYS[1], 0, -1)
for i = #entries, 1, -1 do
    if string.find(entries[i], member, 1, true) then return { claim, entries[i] } end
end
return false
