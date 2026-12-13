-- Rust supplies the exact non-ASCII labels observed and their Address keys.
-- New non-ASCII spellings require a new snapshot. Changes to unrelated
-- heartbeats do not affect this fence.
local function lane_key(label, spellings)
    if not string.find(label, '[\128-\255]') then return string.lower(label) end
    local key = spellings[label]
    if not key then error("lane spelling changed during scope transaction") end
    return key
end
