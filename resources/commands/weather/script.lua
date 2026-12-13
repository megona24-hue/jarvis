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

local url = "https://wttr.in/" .. urlencode(city) .. "?format=3&lang=" .. wttr_lang

local response = jarvis.http.get(url)

if response.ok then
    jarvis.log("info", "Weather: " .. response.body)

    local title = (lang == "ru" and "Погода") or (lang == "ua" and "Погода") or "Weather"
    jarvis.system.notify(title, response.body)

    jarvis.audio.play_ok()
else
    jarvis.log("error", "Failed to fetch weather: " .. (response.error or ("HTTP " .. tostring(response.status))))
    jarvis.audio.play_error()
end

return { chain = false }
