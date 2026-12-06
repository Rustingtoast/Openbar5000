-- A panel showing this listening session, kept up to date as you listen.
-- Shows: openbar.panel.add and set, the parts a panel can have, a button
-- calling back into the script, and a layout that places the panel.

local panel = openbar.panel.add("session", "Session", { tab = "SES" })

local songs = 0          -- songs started this session
local seconds = 0        -- seconds listened this session
local current = nil      -- the song playing, if any
local position = 0       -- seconds into it

local function clock(total)
  total = math.floor(total)
  return string.format("%d:%02d", total // 60, total % 60)
end

local function show()
  local parts = {
    { type = "heading", text = "This session" },
    { type = "text", text = songs .. (songs == 1 and " song" or " songs"), style = "big" },
    { type = "text", text = clock(seconds) .. " listened", style = "muted" },
    { type = "separator" },
  }
  if current then
    table.insert(parts, { type = "text", text = current.title })
    table.insert(parts, { type = "text", text = current.artist, style = "muted" })
    local share = current.duration > 0 and position / current.duration or 0
    table.insert(parts, { type = "progress", value = share })
    table.insert(parts, { type = "button", text = "Skip this one", on_click = function()
      openbar.playback.next()
    end })
  else
    table.insert(parts, { type = "text", text = "Nothing playing.", style = "muted" })
  end
  panel.set(parts)
end

openbar.on("track", function(track)
  songs = songs + 1
  current = track
  position = 0
  show()
end)

openbar.on("second", function(at)
  seconds = seconds + 1
  position = at
  show()
end)

openbar.on("state", function(state)
  if state == "stopped" then
    current = nil
    show()
  end
end)

show()
