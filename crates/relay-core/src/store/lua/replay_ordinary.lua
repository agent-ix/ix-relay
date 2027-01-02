-- Record an ordinary sender request. It deliberately issues no E139 grant
-- and creates no replay message; only the authorized-operator issuer can do that.
-- KEYS: publication fences, source dead letters, target inbox, target in-flight,
--       original log, receipt stream, receipt metadata.
-- ARGV: fence count, typed request, current sender address, recipient queue,
--       original ID, receipt original ID, target binding, log cap, fences, receipt keys.
local fences = tonumber(ARGV[1])
local dead, inbox, inflight = KEYS[fences + 1], KEYS[fences + 2], KEYS[fences + 3]
local originals, receipt_meta = KEYS[fences + 4], KEYS[fences + 6]
local function refused(reason)
    return {0, reason}
end
if not (readable(dead, 'list') and readable(inbox, 'list') and readable(inflight, 'list')
    and readable(originals, 'stream') and receipt_ready()) then
    return redis.error_reply('M22 replay request source is unreadable')
end
local request_json, requester, recipient = ARGV[2], ARGV[3], ARGV[4]
local original_id, receipt_id = ARGV[5], ARGV[6]
local request_ok, request = pcall(cjson.decode, request_json)
local binding_ok, binding = pcall(cjson.decode, ARGV[7])
if not request_ok or type(request) ~= 'table' or not binding_ok or type(binding) ~= 'table'
    or request.original_id ~= original_id or request.requester ~= requester
    or request.recipient ~= binding.address or binding.queue ~= recipient
    or type(request.valid_for_ms) ~= 'number' or request.valid_for_ms <= 0 then
    return refused('request_encoding_invalid')
end
local request_key = 'm22:replay-request:' .. original_id
if redis.call('HEXISTS', receipt_meta, request_key) == 1 then
    return {2, redis.call('HGET', receipt_meta, request_key)}
end
for i = 1, fences do
    local base = 9 + (i - 1) * 3
    local actual
    if ARGV[base] == 'hget' then
        actual = redis.call('HGET', KEYS[i], ARGV[base + 1])
    elseif ARGV[base] == 'habsent' then
        if redis.call('HEXISTS', KEYS[i], ARGV[base + 1]) ~= 0 then return refused('publication_changed') end
        actual = ''
    elseif ARGV[base] == 'before' then
        local time = redis.call('TIME')
        local current = time[1] .. string.format('%03d', math.floor(tonumber(time[2]) / 1000))
        local until_ms = ARGV[base + 2]
        if #current > #until_ms or (#current == #until_ms and current >= until_ms) then
            return refused('publication_changed')
        end
        actual = until_ms
    elseif ARGV[base] == 'since' then
        local time = redis.call('TIME')
        local current = time[1] .. string.format('%03d', math.floor(tonumber(time[2]) / 1000))
        local since_ms = ARGV[base + 2]
        if #current < #since_ms or (#current == #since_ms and current < since_ms) then
            return refused('publication_changed')
        end
        actual = since_ms
    else
        return redis.error_reply('publication fence has unknown kind')
    end
    if actual ~= ARGV[base + 2] then return refused('publication_changed') end
end
local rows = redis.call('XRANGE', originals, original_id, original_id, 'COUNT', 1)
if #rows ~= 1 then return refused('original_unavailable') end
local found, stored = pcall(cjson.decode, rows[1][2][2])
if not found or type(stored) ~= 'table' or type(stored.from) ~= 'string'
    or stored.from ~= requester
    or (stored.to ~= recipient and stored.to ~= binding.address) or stored.assignment ~= nil
    or stored._replay_of ~= nil then return refused('original_ineligible') end
local dead_found = false
local scan_cap = tonumber(ARGV[8])
if not scan_cap or scan_cap < 1 then return refused('custody_scan_bound_invalid') end
if redis.call('LLEN', dead) > scan_cap then return refused('custody_scan_bound_exceeded') end
for _, entry in ipairs(redis.call('LRANGE', dead, 0, scan_cap - 1)) do
    local meta = receipt_metadata(entry)
    if meta and meta.original == receipt_id and meta.recipient == recipient and not meta.delivered then
        dead_found = true
    end
end
if not dead_found then return refused('original_not_retained') end
local function active_original(queue)
    if redis.call('LLEN', queue) > scan_cap then return nil end
    for _, entry in ipairs(redis.call('LRANGE', queue, 0, scan_cap - 1)) do
        local meta = receipt_metadata(entry)
        if meta and meta.original == receipt_id then return true end
    end
    return false
end
local inbox_open, inflight_open = active_original(inbox), active_original(inflight)
if inbox_open == nil or inflight_open == nil then
    return refused('custody_scan_bound_exceeded')
end
if inbox_open or inflight_open then return refused('original_custody_open') end
local events = redis.call('XRANGE', ARGV[#ARGV - 1], '-', '+', 'COUNT', scan_cap + 1)
if #events > scan_cap then return refused('receipt_scan_bound_exceeded') end
local dead_lettered, possible_effect = false, false
for _, row in ipairs(events) do
    local valid, event = pcall(cjson.decode, row[2][2])
    if valid and type(event) == 'table' and event.original_id == receipt_id then
        if event.outcome == 'dead_lettered' then dead_lettered = true end
        if event.outcome == 'delivered' or event.outcome == 'acknowledged'
            or event.outcome == 'acted' or event.outcome == 'consumed' then
            possible_effect = true
        end
    end
end
if not dead_lettered or possible_effect then return refused('original_effect_unresolved') end
redis.call('HSET', receipt_meta, request_key, request_json)
return {1, original_id}
