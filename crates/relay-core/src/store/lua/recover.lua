-- KEYS: delivery inbox, delivery log, agents, operator pauses, scopes, revisions, program,
-- session pause, ordinary in-flight, last activity, watcher, work events, watcher capability,
-- ordinary inbox, delivery in-flight, scoped readiness, scoped lease.
-- ARGV: request, target, proof, scope lane, folded lane, spellings, message, log cap,
-- program revision, recovery folds, wake deadline, scoped owner, scoped lease ID,
-- exact scoped lease, terminal source observation, and the two delivery receipt keys.
local r, target, lane, key = cjson.decode(ARGV[1]), ARGV[2], ARGV[4], ARGV[5]
local now, spellings = now_ms(''), cjson.decode(ARGV[6])
local scoped = ARGV[12] ~= ''
local terminal_source = tonumber(ARGV[15])
if now < r.observed_at_ms or now - r.observed_at_ms > 10000
    or redis.call('HGET', KEYS[3], target) ~= ARGV[3]
    or redis.call('HGET', KEYS[7], 'revision') ~= ARGV[9] then return 0 end
if scoped and terminal_source > 0 then
    if now >= tonumber(ARGV[11]) or terminal_source > now or now - terminal_source > 10000
        or redis.call('GET', KEYS[16]) ~= ARGV[12]
        or redis.call('GET', KEYS[17]) ~= ARGV[14] then return 0 end
end
local registrations = redis.call('HGETALL', KEYS[3])
for i = 1, #registrations, 2 do
    if registrations[i] ~= target then
        local reg = cjson.decode(registrations[i+1])
        if type(reg.place) == 'table' and type(reg.place.herdr_ids) == 'table' then
            local addr = reg.machine .. ':' .. reg.place.workspace .. ':' .. reg.place.tab
            if lane_key(addr, spellings) == key then return 0 end
        end
    end
end
local pauses = redis.call('HGETALL', KEYS[4])
for i = 1, #pauses, 2 do
    if lane_key(pauses[i], spellings) == key then
        local until_ms = cjson.decode(pauses[i+1]).until_ms
        if not until_ms or until_ms == cjson.null or until_ms > now then return 0 end
    end
end
if (redis.call('GET', KEYS[8]) or 'null') ~= 'null' then return 0 end
-- Refuse if another assignment, worker or session-pause report intervened.
-- A very busy bus is inconclusive, never permission to send.
local changes = redis.call('XRANGE', KEYS[12], string.format('%d-0', r.observed_at_ms), '+', 'COUNT', 129)
if #changes > 128 then return 0 end
for _, event in ipairs(changes) do
    local fields = event[2]
    for i = 1, #fields, 2 do
        if fields[i] == 'binding' and cjson.decode(fields[i+1]).session == r.session then return 0 end
    end
end
local raw = redis.call('HGET', KEYS[5], lane)
if not raw then return 0 end
local scope = cjson.decode(raw)
if scope.set_at_ms ~= r.scope_set_at_ms or #scope.refs ~= #r.assigned then return 0 end
for i, ref in ipairs(scope.refs) do
    if ref.kind ~= 'ticket' or string.upper(ref.id) ~= r.assigned[i] then return 0 end
end
-- One bounded record per lane. Only a new assignment replaces the old budget.
local revision = redis.call('HGET', KEYS[6], key) or '0'
local field = 'recover:' .. key
local prior = redis.call('HGET', KEYS[6], field)
local budget = prior and cjson.decode(prior) or {}
if budget.rev ~= revision then budget = {rev=revision, n=0} end
if budget[r.claim] then return 4 end
if (budget.last and now - budget.last < 10000) or budget.n >= 1024 or redis.call('LLEN', KEYS[1]) > 0 or redis.call('LLEN', KEYS[9]) > 0 then return 0 end
if scoped and (redis.call('GET', KEYS[16]) ~= ARGV[12]
    or redis.call('LLEN', KEYS[14]) > 0 or redis.call('LLEN', KEYS[15]) > 0) then return 0 end
local activity = redis.call('HGET', KEYS[10], 'any')
if r.mode ~= 'claim' then
    if not scoped then
        local watcher = redis.call('GET', KEYS[11])
        if not watcher or redis.call('GET', KEYS[13]) ~= watcher then return 0 end
    end
    if not activity then return 0 end
    local last = cjson.decode(activity)
    if last.session ~= r.session or (last.kind ~= 'stop' and last.kind ~= 'idle')
        or last.last_class == 'question' then return 0 end
end
if r.mode == 'observe' then return 1 end
budget[r.claim], budget.n = true, budget.n + 1
budget.last = now
local encoded = cjson.encode(budget)
if r.mode == 'wake' then
    if not readable(KEYS[2], 'stream') or not receipt_ready() then return 0 end
    local reg = cjson.decode(ARGV[3])
    local fence = {until_ms=now+30000, inbox=KEYS[1], address=reg.machine..':'..reg.place.workspace..':'..reg.place.tab, key=key, rev=revision,
        observed=r.observed_at_ms, events=KEYS[12], folds=cjson.decode(ARGV[10]),
        program_revision=ARGV[9], pane=r.pane, session=r.session,
        activity=redis.sha1hex(activity), keys={KEYS[3],KEYS[4],KEYS[6],KEYS[7],KEYS[8],KEYS[10]}}
    if scoped then
        if terminal_source > 0 then fence.until_ms = math.min(fence.until_ms, tonumber(ARGV[11])) end
        fence.route = {ready=KEYS[16], owner=ARGV[12], lease=KEYS[17], lease_id=ARGV[13],
            ordinary_inbox=KEYS[14], ordinary_inflight=KEYS[9]}
    end
    local id = redis.call('XADD', KEYS[2], 'MAXLEN', '~', ARGV[8], '*', 'msg', ARGV[7])
    local marked = receipt_entry(ARGV[7], {original=id..'/1', recipient=target, recovery=fence})
    receipt_append(marked, 'queued', now)
    redis.call('RPUSH', KEYS[1], marked)
end
redis.call('HSET', KEYS[6], field, encoded)
if r.mode == 'wake' then return 3 end
return 2
