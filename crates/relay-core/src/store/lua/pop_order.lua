-- KEYS: inbox, inflight, batch id counter
-- ARGV: entry, popper letter, lease ms, native queue identity, max in-flight batches,
--       receipt stream, receipt metadata
-- Moves exactly one inbox entry into flight, wherever it stands, and leaves the rest
-- in order. Returns {batch id, entry}; id 0 when the entry left the inbox or the
-- in-flight cap is reached, -1 when a key has the wrong type.
local counter = readable(KEYS[3], 'string') and (redis.call('GET', KEYS[3]) or '0') or 'x'
if not (readable(KEYS[1], 'list') and readable(KEYS[2], 'list') and receipt_ready())
    or #counter > 17 or string.find(counter, '%D') then
    return { -1, '' }
end
local found = false
for _, entry in ipairs(redis.call('LRANGE', KEYS[1], 0, -1)) do
    if entry == ARGV[1] then found = true break end
end
if not found then return { 0, '' } end
local batches, seen = 0, {}
for _, row in ipairs(redis.call('LRANGE', KEYS[2], 0, -1)) do
    local id = parse(row)
    if id and not seen[id] then
        seen[id] = true
        batches = batches + 1
    end
end
if batches + 1 > tonumber(ARGV[5]) then return { 0, '' } end

local now = now_ms('')
local id = redis.call('INCR', KEYS[3])
local entry = ARGV[1]
local metadata = receipt_metadata(entry)
if metadata then
    metadata.attempt = 'claim/' .. ARGV[4] .. '/' .. tostring(id)
    metadata.delivered = nil
    entry = receipt_entry(entry, metadata)
    receipt_append(entry, 'attempt_started', now)
    receipt_pending(entry, now)
else
    receipt_gap(now)
end
-- Destination first, source last.
redis.call('RPUSH', KEYS[2], make_row(id, ARGV[2], now + tonumber(ARGV[3]), entry))
redis.call('LREM', KEYS[1], 1, ARGV[1])
return { id, entry }
