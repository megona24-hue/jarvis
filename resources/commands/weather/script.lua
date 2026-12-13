-- weather command using wttr.in API

local lang = jarvis.context.language

-- city: from the slot (needs the GLiNER model), else from the phrase text,
-- else the saved one, else Moscow
local phrase = jarvis.context.phrase or ""
local city = jarvis.context.slots.city
if city == nil or city == "" then
    city = phrase:match("%sв%s+(.+)$") or phrase:match("%sво%s+(.+)$")
        or phrase:match("%sin%s+(.+)$")
end
if city == nil or city == "" then
    city = jarvis.state.get("city") or "Moscow"
end

jarvis.log("info", "Fetching weather for: " .. city)

-- percent-encode the city (spaces, cyrillic)
local function urlencode(s)
    return (tostring(s):gsub("[^%w%-_%.~]", function(c)
        return string.format("%%%02X", string.byte(c))
    end))
end

-- wttr.in knows "ru" and "uk", not "ua"
local wttr_lang = lang == "ua" and "uk" or lang

-- "Москва: Ясно, +5°C" (place, condition, temperature; no emoji so it can be read aloud)
local url = "https://wttr.in/" .. urlencode(city) .. "?format=%l:+%C,+%t&lang=" .. wttr_lang

local response = jarvis.http.get(url)

if response.ok then
    jarvis.log("info", "Weather: " .. response.body)

    local title = (lang == "ru" and "Погода") or (lang == "ua" and "Погода") or "Weather"
    jarvis.system.notify(title, response.body)

    -- read it aloud with the offline voice, if one is installed
    -- (in the forecast's language, even if the setting changed meanwhile)
    -- only speak what looks like a forecast line ("Place: Condition, +5°C"),
    -- not whatever else the server might send back
    -- trim trailing whitespace by scanning back (linear, unlike "%s+$")
    local raw = response.body
    local last = #raw
    while last > 0 and raw:find("^%s", last) do last = last - 1 end
    local body = raw:sub(1, last)
    -- character count (UTF-8 lead bytes), works without the utf8 library
    local chars = select(2, body:gsub("[^\128-\191]", ""))
    local looks_like_forecast = chars <= 160 and not body:find("\n")
        and body:match("^[^:]+: .+, [+-]?%d+°[CF]$") ~= nil
    local spoke = false
    if looks_like_forecast and jarvis.audio.can_say(lang) then
        local degrees = (lang == "ru" and " градусов") or (lang == "ua" and " градусів") or " degrees"
        local spoken = body:gsub("°[CF]", degrees)
        spoke = jarvis.audio.say_lang(spoken, lang)
    end
    if not spoke then
        jarvis.audio.play_ok()
    end
else
    jarvis.log("error", "Failed to fetch weather: " .. (response.error or ("HTTP " .. tostring(response.status))))
    jarvis.audio.play_error()
end

return { chain = false }
