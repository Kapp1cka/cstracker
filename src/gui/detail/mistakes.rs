//! What went wrong: trades, opening duels and the moments that cost the most.

use eframe::egui::{
    PopupCloseBehavior,
    containers::menu::{MenuButton, MenuConfig},
};

use super::{
    overview::{Tile, tile_row},
    *,
};

/// Moments listed until somebody asks for the rest.
const SHOWN: usize = 8;
/// A share of fewer duels than this is neither good nor bad.
const ENOUGH: u32 = 5;
/// From here a moment is marked as costly, in percentage points.
const COSTLY: f32 = -10.0;

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Moments {
    #[default]
    All,
    Deaths,
    MissedTrades,
}

impl Moments {
    fn include(self, k: &Kill, id: u64) -> bool {
        let (death, missed) = (k.victim == id, missed_trade(k, id));
        match self {
            Self::All => death || missed,
            Self::Deaths => death,
            Self::MissedTrades => missed,
        }
    }
}

impl Detail {
    pub(super) fn mistakes(&mut self, ui: &mut Ui, saved: &Saved, player: &PlayerStats) {
        let m = &saved.result;
        let id = player.steam_id;
        trade_tiles(ui, m, player);
        ui.add_space(14.0);

        ui.label(style::heading("Costliest moments", 17.0));
        ui.label(muted(
            "Deaths, and teammates who died nearby and were not traded. \
             The number is the win chance the team lost.",
        ));
        ui.horizontal_wrapped(|ui| {
            for (moments, name) in [
                (Moments::All, "All"),
                (Moments::Deaths, "Deaths"),
                (Moments::MissedTrades, "Missed trades"),
            ] {
                let count = m.kills.iter().filter(|k| moments.include(k, id)).count();
                let text = format!("{name} ({count})");
                ui.selectable_value(&mut self.moments, moments, text);
            }
        });
        ui.add_space(4.0);

        let wanted = m.kills.iter().filter(|k| self.moments.include(k, id));
        let mut found: Vec<(&Kill, Option<f32>)> = wanted.map(|k| (k, cost(m, k))).collect();
        found.sort_by(|a, b| a.1.unwrap_or(0.0).total_cmp(&b.1.unwrap_or(0.0)));
        if found.is_empty() {
            ui.label("Nothing to show.");
        }
        let shown = if self.all_moments { found.len() } else { SHOWN };
        for &(k, cost) in found.iter().take(shown) {
            self.moment(ui, saved, k, cost, id);
        }
        if found.len() > shown {
            ui.add_space(4.0);
            let text = format!("Show all {}", found.len());
            self.all_moments = ui.button(text).clicked();
        }
    }

    fn moment(&mut self, ui: &mut Ui, saved: &Saved, k: &Kill, cost: Option<f32>, id: u64) {
        let m = &saved.result;
        let content = |ui: &mut Ui| {
            ui.set_width(ui.available_width());
            let (rect, chip) = ui.allocate_exact_size(vec2(66.0, 44.0), Sense::hover());
            let costly = cost.is_some_and(|c| c <= COSTLY);
            let (fill, color) = if costly {
                (style::tint(style::BAD), style::TEXT)
            } else {
                (style::RAISED, style::MUTED)
            };
            ui.painter().rect_filled(rect, 6.0, fill);
            // Adding zero turns -0 into 0.
            let text = cost.map_or("–".to_owned(), |c| format!("{:.0} %", c.round() + 0.0));
            let font = style::bold(16.0);
            style::paint_text(ui, rect, Align2::CENTER_CENTER, &text, font, color);
            chip.widget_info(|| WidgetInfo::labeled(Role::Label, true, &text));
            chip.on_hover_text(COST);
            ui.add_space(4.0);
            ui.vertical(|ui| {
                // The rest is for the buttons.
                ui.set_max_width(ui.available_width() - 170.0);
                ui.style_mut().wrap_mode = Some(TextWrapMode::Truncate);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(style::heading(&what_happened(m, k, id), 15.0));
                ui.label(muted(&details(m, k, id)));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let watch = ui.add(style::primary("Watch"));
                if watch.on_hover_text("In the 2D replay").clicked() {
                    self.watch(m, k.tick);
                }
                // Stays open, so that both commands can be copied.
                let stay = PopupCloseBehavior::CloseOnClickOutside;
                MenuButton::new("In CS2")
                    .config(MenuConfig::new().close_behavior(stay))
                    .ui(ui, |ui| self.in_game(ui, saved, k));
            });
        };
        Frame::new()
            .fill(style::CARD)
            .corner_radius(8)
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| ui.horizontal(content));
    }

    fn in_game(&mut self, ui: &mut Ui, saved: &Saved, k: &Kill) {
        // Menus hide the background of buttons.
        ui.visuals_mut().widgets.inactive.weak_bg_fill = style::RAISED;
        ui.set_max_width(380.0);
        if !saved.demo.exists() {
            let gone = format!("The demo is no longer at {}.", saved.demo.display());
            ui.label(RichText::new(gone).color(style::BAD));
            ui.label("Import it again from its new place.");
            return;
        }
        ui.label(muted("1. Open the demo from the CS2 console."));
        let open = format!("playdemo \"{}\"", saved.demo.display());
        self.copy_button(ui, "Copy demo command", open);
        ui.label(muted(
            "2. When it plays, jump 20 seconds before this moment.",
        ));
        self.copy_jump(ui, &saved.result, k.tick);
    }
}

type Share = (&'static str, &'static str, fn(&PlayerStats) -> Ratio);

const TRADES: [Share; 5] = [
    ("Trade kills", TRADE_KILLS, |p| p.trade_kills),
    (
        "Deaths traded",
        "Deaths with a teammate a short walk away, and how many of them were avenged \
         within 5 seconds.",
        |p| p.traded_deaths,
    ),
    (
        "Opening duels won",
        "Rounds with the first kill, out of those with the first kill or the first death.",
        |p| p.opening_duels,
    ),
    (
        "Won after opening kill",
        "Rounds the team won after this player got the first kill.",
        |p| p.won_after_opening_kill,
    ),
    (
        "Won after opening death",
        "Rounds the team won after this player died first.",
        |p| p.won_after_opening_death,
    ),
];

fn trade_tiles(ui: &mut Ui, m: &Match, player: &PlayerStats) {
    let tiles = TRADES.map(|(name, hint, get)| {
        let mine = get(player);
        let average = mean(m.players().filter_map(|p| get(p).percent()));
        let color = if mine.all < ENOUGH {
            style::TEXT
        } else {
            judge(mine.percent(), average, Some(true))
        };
        Tile {
            name,
            hint,
            value: out_of(mine),
            below: format!("everyone {}", Unit::Percent.show(average)),
            color,
        }
    });
    tile_row(ui, &tiles);
}

const COST: &str = "How much the death lowered the team's chance to win the round.";

/// Win chance the victim's team lost with this death.
fn cost(m: &Match, k: &Kill) -> Option<f32> {
    let fights = |i: &&Impact| matches!(i.cause, Cause::Fight | Cause::Trade) && i.points < 0.0;
    let at_death = m
        .impacts
        .iter()
        .filter(|i| i.tick == k.tick && i.player == k.victim);
    at_death.filter(fights).map(|i| i.points).reduce(f32::min)
}

fn missed_trade(k: &Kill, id: u64) -> bool {
    k.traded_by.is_none() && k.could_trade.contains(&id)
}

fn what_happened(m: &Match, k: &Kill, id: u64) -> String {
    let name = |id| player_name(m, id);
    let weapon = weapon_name(&k.weapon);
    if k.victim != id {
        let killer = k.killer.map_or("nobody", name);
        return format!(
            "Missed trade: {} killed by {killer} ({weapon})",
            name(k.victim)
        );
    }
    match k.killer {
        Some(killer) if killer == id => format!("Killed yourself ({weapon})"),
        Some(killer) if k.by_enemy() => format!("Killed by {} ({weapon})", name(killer)),
        Some(killer) => format!("Killed by teammate {} ({weapon})", name(killer)),
        None => "Died without a killer".to_owned(),
    }
}

/// When and where it happened, and what else was wrong.
fn details(m: &Match, k: &Kill, id: u64) -> String {
    let round = m.rounds.iter().find(|r| r.num == k.round);
    let side = m.team_of(id).zip(round);
    let side = side.map_or("", |(team, r)| side_name(m.side_of(team, r)));
    let when = clock(m, k.round, k.tick);
    let mut details = vec![format!("Round {} as {side} at {when}", k.round)];
    details.extend(k.place.as_deref().map(place_name));
    if k.victim == id {
        if k.opening {
            details.push("first death of the round".to_owned());
        }
        if k.traded_by.is_some() {
            details.push("traded".to_owned());
        } else if !k.could_trade.is_empty() {
            details.push(format!("not traded by {} nearby", k.could_trade.len()));
        }
        if !k.unused.is_empty() {
            details.push(format!("unused {}", k.unused.join(", ")));
        }
    }
    details.join(" · ")
}
