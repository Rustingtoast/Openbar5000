-- Remembers where a song's intro ends: play to just past the intro, then
-- Plugins > Skip intro from here. Next time the song starts there.

local function key(track)
  return "intro:" .. track.path
end

openbar.on("track", function(track)
  if track == nil then return end
  local skip = openbar.storage.get(key(track))
  if skip then
    openbar.playback.seek(skip)
  end
end)

openbar.menu.add("Skip intro from here", function()
  local track = openbar.track()
  if track == nil then return end
  local at = math.floor(openbar.position())
  openbar.storage.set(key(track), at)
  openbar.notify("\u{201c}" .. track.title .. "\u{201d} will start at " .. at .. " s")
end)

openbar.menu.add("Forget this song's intro", function()
  local track = openbar.track()
  if track == nil then return end
  openbar.storage.set(key(track), nil)
  openbar.notify("Intro forgotten")
end)
