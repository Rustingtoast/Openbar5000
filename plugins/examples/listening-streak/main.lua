-- Counts the seconds listened to (the `second` event comes once a second
-- while playing) and cheers at every full hour. Kept between runs.

local total = openbar.storage.get("seconds") or 0

openbar.on("second", function()
  total = total + 1
  -- Saved once a minute, not every second.
  if total % 60 == 0 then
    openbar.storage.set("seconds", total)
  end
  if total % 3600 == 0 then
    openbar.notify("\u{1f389} " .. (total // 3600) .. " hours of music!")
  end
end)

openbar.on("quit", function()
  openbar.storage.set("seconds", total)
end)

openbar.menu.add("How long have I listened?", function()
  local minutes = total // 60
  openbar.notify(string.format("%d h %02d min of music so far", minutes // 60, minutes % 60))
end)
