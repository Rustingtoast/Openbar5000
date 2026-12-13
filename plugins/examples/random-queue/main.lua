-- Plugins > Queue a Random Song adds one to the end of the queue;
-- Plugins > Play a Random Song Next puts one first. Shows the `playlist`
-- permission: songs are counted from 1, as in openbar.playlist().

local function random_song()
  local songs = openbar.playlist()
  if #songs == 0 then
    openbar.notify("The playlist is empty")
    return nil
  end
  local n = math.random(#songs)
  return n, songs[n]
end

openbar.menu.add("Queue a Random Song", function()
  local n, song = random_song()
  if n == nil then return end
  openbar.playlist.enqueue(n)
  openbar.notify("Queued \u{201c}" .. song.title .. "\u{201d}")
end)

openbar.menu.add("Play a Random Song Next", function()
  local n, song = random_song()
  if n == nil then return end
  openbar.playlist.play_next(n)
  openbar.notify("Up next: \u{201c}" .. song.title .. "\u{201d}")
end)
