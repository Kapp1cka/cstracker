# CS Tracker

Find out why you lost the round. CS Tracker reads your CS2 demos and shows your stats, your costliest mistakes and your best moments. Everything stays on your PC: no account, no subscription, no ads.

### [⬇ Download for Windows](https://github.com/Kapp1cka/cstracker/releases/latest)

![Overview of a match](docs/overview.png)

## Get started

1. Download the zip from the link above and unzip it into a folder of its own, for example `C:\Games`.
2. Open `cstracker.exe`. Windows may warn about an unknown publisher, because the app is not signed. Choose **More info**, then **Run anyway**.
3. Drop a demo into the window, or open **Import** and load your last matches from Steam. For Steam, be logged in and close CS2 first.
4. Open the match, pick yourself in the player list and press **This is me**.

The first import needs the internet, because it downloads map data.

You need 64-bit Windows 10 or 11. It opens demos from Premier, Competitive, Wingman and FACEIT (`.dem`, `.dem.gz`, `.dem.bz2` and `.dem.zst`).

## What it does

**Mistakes.** Your deaths and missed trades, starting with those that cost your team the most win chance.

![Costliest moments of a match](docs/mistakes.png)

**2D replay.** Watch any moment from above, with health, weapons, money and the kill feed.

![2D replay](docs/replay.png)

**Profile.** Your averages over all matches, and your aim next to the average player of each rank. It also shows your clutches, what differs between wins and losses, the places where you keep dying, and charts of your last 20 matches. Wingman and 5v5 are kept apart.

![Your aim on the rank ladder](docs/profile.png)

**Maps.** Where you die and where you get kills, over many matches.

![Heatmap of deaths](docs/maps.png)

There is more:

- **Aim, utility and impact** for all players in the match
- **Highlights:** multi-kills, clutches and ninja defuses, best first
- **Videos:** record highlights from the game as MP4
- **Live clips:** let OBS save your good rounds while you play (new, not yet tested in a real match)

## How the main numbers work

| Number | Meaning |
|---|---|
| Aim score | All six aim stats in one number from 0 to 100. 50 is the average player on Leetify, and FACEIT level 10 averages about 72. Crosshair placement, time to damage and counter-strafing count one and a half times |
| Utility score | How well your flashes, HE grenades and molotovs worked, from 0 to 100. Unused grenades and how many you threw count half |
| Impact | How much you changed your team's chance to win, on average per round |
| Trade kills | Teammates who died a short walk from you and whose killer you killed within 5 seconds |
| KAST | Rounds where you got a kill or an assist, survived, or were traded |
| Crosshair placement | How far you turned between seeing an enemy and hitting them |
| Time to damage | Time from seeing an enemy to hitting them |
| Counter-strafing | Rifle shots fired while almost standing still |

Hover over a number in the app for more.

## Good to know

- Impact was learned from 5v5 matches, so it is a rough guess in Wingman.
- Aim stats are compared with averages that [Leetify](https://leetify.com) shows on public profiles, for the rank you pick. The utility score compares you with a few of the author's matches, so take it as a rough guide.
- Both scores were made for 5v5, so they are less exact in Wingman.
- Aim stats need the walls of the map. They are missing on workshop maps.
- Valve keeps match demos for about a month. Older ones cannot be downloaded.
- Recording a video starts CS2 with `-insecure`, so you cannot play online until it is done.

## Your files

Matches, videos and settings are in the `data` folder next to `cstracker.exe`. To move the app, move the whole folder. To remove it, turn off Live clips first if you use them, then delete the folder.

The app goes online only to download:

- map data, and the free tools for Steam import and recording, from GitHub
- your demos, from Valve

Live clips also add one small file to the `cfg` folder of CS2, which tells the game to report rounds to the app. **Turn off** removes it.

## Build it yourself

Install [Rust](https://rustup.rs), then run this in the project folder:

```powershell
cargo run --release
```

Some of the tests need real demos, which are not in this repo.

## Thanks to

- [awpy](https://github.com/pnxenopoulos/awpy) and [cs2-win-prob](https://github.com/pnxenopoulos/cs2-win-prob) by Peter Xenopoulos: demo reading, map data and the win chance model
- [boiler-writter](https://github.com/akiver/boiler-writter) by AkiVer: finding Steam matches
- [HLAE](https://github.com/advancedfx/advancedfx) and [FFmpeg](https://ffmpeg.org): recording videos
- [egui](https://github.com/emilk/egui): the window
- [Poppins](https://github.com/itfoundry/Poppins) by Indian Type Foundry: the font

CS Tracker is not made or supported by Valve.
