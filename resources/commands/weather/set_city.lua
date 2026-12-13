-- set city for weather command

local phrase = jarvis.context.phrase
local lang = jarvis.context.language

-- city from the slot, else whatever follows "город"/"city"/"місто" in the phrase
local city = jarvis.context.slots.city
if city == nil or city == "" then
    city = phrase:match("город%s+на%s+(.+)") or phrase:match("город%s+(.+)")
        or phrase:match("city%s+to%s+(.+)") or phrase:match("city%s+is%s+(.+)")
        or phrase:match("city%s+(.+)") or phrase:match("місто%s+(.+)")
end

if city then
    city = city:gsub("^%s*(.-)%s*$", "%1") -- trim
end

-- "set city to" / "смени город на" with nothing after: keep the saved city
local particles = { ["на"] = true, ["to"] = true, ["is"] = true }
if city and particles[city] then
    city = nil
end

if city and city ~= "" then
    -- save to state (shared with weather command)
    jarvis.state.set("city", city)

    local msg = lang == "en"
        and "City set to: " .. city
        or "Город установлен: " .. city

    jarvis.log("info", msg)
    jarvis.system.notify("Jarvis", msg)
    jarvis.audio.play_ok()
else
    local msg = lang == "en"
        and "Could not determine city"
        or "Не удалось определить город"

    jarvis.log("warn", msg)
    jarvis.audio.play_not_found()
end

return { chain = false }
