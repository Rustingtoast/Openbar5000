-- Says what's playing whenever a new song starts.

openbar.on("track", function(track)
  if track == nil then return end
  local who = track.artist ~= "" and (" \u{2014} " .. track.artist) or ""
  openbar.notify("\u{266b} " .. track.title .. who)
end)
