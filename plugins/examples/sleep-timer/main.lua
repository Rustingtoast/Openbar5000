-- Fades the music out and pauses after a while: Plugins > Sleep in ...

local timer = nil
local fade = nil

local function cancel()
  if timer then openbar.cancel(timer) end
  if fade then openbar.cancel(fade) end
  timer, fade = nil, nil
end

local function fall_asleep()
  -- Down a little every half second for 10 seconds, then pause and put the
  -- volume back for next time.
  local start = openbar.volume()
  local steps = 20
  local step = 0
  fade = openbar.every(0.5, function()
    step = step + 1
    openbar.playback.set_volume(start * (1 - step / steps))
    if step >= steps then
      openbar.playback.pause()
      openbar.playback.set_volume(start)
      cancel()
      openbar.notify("Good night \u{1f319}")
    end
  end)
end

for _, minutes in ipairs({15, 30, 60}) do
  openbar.menu.add("Sleep in " .. minutes .. " minutes", function()
    cancel()
    timer = openbar.after(minutes * 60, fall_asleep)
    openbar.notify("Sleeping in " .. minutes .. " minutes")
  end)
end

openbar.menu.add("Cancel sleep timer", function()
  cancel()
  openbar.notify("Sleep timer off")
end)
