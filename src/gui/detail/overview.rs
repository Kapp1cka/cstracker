use eframe::egui::Color32;

use super::*;

impl Detail {
    pub(super) fn overview(&mut self, ui: &mut Ui, m: &Match, player: &PlayerStats) {
        let id = player.steam_id;
        tiles(ui, m, player, self.rank);
        ui.add_space(12.0);
        let title = format!("Rounds of {}", player.name);
        if let Some(tick) = style::card(ui, &title, |ui| round_strip(ui, m, id)) {
            self.watch(m, tick + (WATCH_SECS * m.tick_rate) as i32);
        }

        let everyone: Vec<_> = m.players().map(|p| overview_values(m, p)).collect();
        let columns = OVERVIEW.map(|(name, hint, _)| Column { name, hint });
        // The winner first.
        let mut teams = [0, 1];
        teams.sort_by_key(|&t| std::cmp::Reverse(m.teams[t].score));
        for team in teams {
            let (us, them) = (m.teams[team].score, m.teams[1 - team].score);
            let (word, color) = match us.cmp(&them) {
                std::cmp::Ordering::Greater => ("WIN", style::GOOD),
                std::cmp::Ordering::Less => ("LOSS", style::BAD),
                std::cmp::Ordering::Equal => ("DRAW", style::WARN),
            };
            let players = &m.teams[team].players;
            let rows: Vec<Row> = players
                .iter()
                .map(|p| {
                    let values = overview_values(m, p).into_iter().enumerate();
                    let cells = values.map(|(i, (value, text))| {
                        let column = everyone.iter().filter_map(|v| v[i].0);
                        let most = column.clone().fold(0.0, f32::max);
                        let average = rank_average(self.rank, i).or(mean(column));
                        let color = judge(value, average, OVERVIEW[i].2);
                        let bar = match value {
                            Some(v) if v > 0.0 && most > 0.0 => v / most,
                            _ => 0.0,
                        };
                        Cell {
                            color,
                            bar,
                            ..Cell::plain(text)
                        }
                    });
                    Row {
                        name: p.name.clone(),
                        hint: "",
                        strip: Some(color),
                        selected: p.steam_id == id,
                        cells: cells.collect(),
                    }
                })
                .collect();
            let look = Table {
                id: ["team0", "team1"][team],
                title: ["Started T", "Started CT"][team],
                pill: Some((word, color)),
                name_width: 150.0,
                clickable: true,
            };
            let clicked = ScrollArea::horizontal()
                .id_salt(look.id)
                .show(ui, |ui| table(ui, &look, &columns, &rows))
                .inner;
            if let Some(i) = clicked {
                self.player = Some(players[i].steam_id);
            }
        }
        ui.label(muted(&format!(
            "Green is better and red is worse by a tenth or more. Aim stats are compared with \
             the average {} player, the rest with everyone in the match.",
            self.rank.name()
        )));
    }
}

/// Name, explanation and whether more is better.
const OVERVIEW: [(&str, &str, Option<bool>); 13] = [
    ("K", "Kills", Some(true)),
    ("D", "Deaths", Some(false)),
    ("A", "Assists, including flash assists", Some(true)),
    ("ADR", "Average damage per round", Some(true)),
    ("Impact", IMPACT, Some(true)),
    ("Aim", AIM_SCORE, Some(true)),
    ("Utility", UTILITY_SCORE, Some(true)),
    ("Crosshair", CROSSHAIR, Some(false)),
    ("Time to damage", TTD, Some(false)),
    ("Counter-strafing", COUNTER_STRAFE, Some(true)),
    ("Accuracy", ACCURACY, Some(true)),
    (
        "Opening duels",
        "First kills out of first kills and first deaths",
        None,
    ),
    ("Trade kills", TRADE_KILLS, None),
];

/// What a rank averages in the aim columns of `OVERVIEW`. The others are not known.
fn rank_average(rank: Rank, column: usize) -> Option<f32> {
    match column {
        5 => Some(rank.aim_score()),
        7..=10 => Some(rank.aim()[column - 7]),
        _ => None,
    }
}

/// The number to compare and how it reads, for each column of `OVERVIEW`.
fn overview_values(m: &Match, p: &PlayerStats) -> [(Option<f32>, String); 13] {
    let aim = p.aim.as_ref().map(|a| &a.total);
    let count = |n: i32| (Some(n as f32), n.to_string());
    let show = |unit: Unit, value| (value, unit.show(value));
    let of = |r: Ratio| (Some(r.good as f32), out_of(r));
    [
        count(p.kills),
        count(p.deaths),
        count(p.assists),
        (Some(p.adr), format!("{:.1}", p.adr)),
        show(Unit::Points, m.points_per_round(p.steam_id, None, None)),
        show(Unit::Score, aim.map(rating::aim)),
        show(Unit::Score, Some(rating::utility(m, p).0)),
        show(Unit::Degrees, aim.and_then(|a| a.crosshair_deg)),
        show(Unit::Ms, aim.and_then(|a| a.ttd_ms)),
        show(Unit::Percent, aim.and_then(|a| a.counter_strafe.percent())),
        show(Unit::Percent, aim.and_then(|a| a.accuracy.percent())),
        of(p.opening_duels),
        of(p.trade_kills),
    ]
}

pub struct Tile {
    pub name: &'static str,
    pub hint: &'static str,
    pub value: String,
    pub below: String,
    pub color: Color32,
}

/// The most important numbers of one player.
fn tiles(ui: &mut Ui, m: &Match, player: &PlayerStats, rank: Rank) {
    const SHOWN: [usize; 4] = [3, 4, 5, 6];
    let values = overview_values(m, player);
    let everyone: Vec<_> = m.players().map(|p| overview_values(m, p)).collect();
    let mut tiles = vec![Tile {
        name: "Kills / deaths / assists",
        hint: "Assists include flash assists",
        value: format!("{} / {} / {}", player.kills, player.deaths, player.assists),
        below: format!(
            "K/D {:.2}",
            player.kills as f32 / player.deaths.max(1) as f32
        ),
        color: style::TEXT,
    }];
    for i in SHOWN {
        let (name, hint, higher) = OVERVIEW[i];
        let ranked = rank_average(rank, i);
        let average = ranked.or(mean(everyone.iter().filter_map(|v| v[i].0)));
        let who = ranked.map_or("everyone", |_| rank.short());
        let unit = match name {
            "Impact" => Unit::Points,
            "Aim" | "Utility" => Unit::Score,
            _ => Unit::Count,
        };
        tiles.push(Tile {
            name,
            hint,
            value: values[i].1.clone(),
            below: format!("{who} {}", unit.show(average)),
            color: judge(values[i].0, average, higher),
        });
    }
    tile_row(ui, &tiles);
}

pub fn tile_row(ui: &mut Ui, tiles: &[Tile]) {
    const GAP: f32 = 8.0;
    let columns = if ui.available_width() > 800.0 {
        tiles.len()
    } else {
        3
    };
    let width = (ui.available_width() - GAP * (columns as f32 - 1.0)) / columns as f32;
    for line in tiles.chunks(columns) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            for tile in line {
                let (rect, response) = ui.allocate_exact_size(vec2(width, 82.0), Sense::hover());
                response.on_hover_text(tile.hint);
                ui.painter().rect_filled(rect, 8.0, style::CARD);
                let inside = UiBuilder::new()
                    .max_rect(rect.shrink2(vec2(12.0, 9.0)))
                    .layout(Layout::top_down(Align::LEFT));
                let ui = &mut ui.new_child(inside);
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(RichText::new(tile.name).size(12.0).color(style::MUTED));
                ui.label(style::heading(&tile.value, 20.0).color(tile.color));
                ui.label(RichText::new(&tile.below).size(11.5).color(style::MUTED));
            }
        });
    }
}

/// Every round as a block above the line when won and below it when lost, in
/// the color of the side that won. Kills of the player are below. Returns the
/// start of a clicked round.
fn round_strip(ui: &mut Ui, m: &Match, id: u64) -> Option<i32> {
    const BLOCK: f32 = 18.0;
    const NAMES: f32 = 44.0;
    let ours = m.team_of(id).unwrap_or(0);
    let count = m.rounds.len().max(1) as f32;
    let width = ((ui.available_width() - NAMES) / count).min(40.0);
    let muted = |ui: &Ui, at: Pos2, align, text: &str| {
        let font = FontId::proportional(12.0);
        ui.painter().text(at, align, text, font, style::MUTED);
    };
    let (area, _) = ui.allocate_exact_size(
        vec2(NAMES + width * count, 2.0 * BLOCK + 38.0),
        Sense::hover(),
    );
    let middle = area.top() + BLOCK + 1.0;
    let won_row = pos2(area.left(), middle - BLOCK / 2.0);
    muted(ui, won_row, Align2::LEFT_CENTER, "Won");
    let lost_row = pos2(area.left(), middle + BLOCK / 2.0);
    muted(ui, lost_row, Align2::LEFT_CENTER, "Lost");
    let kills_row = pos2(area.left(), area.top() + 2.0 * BLOCK + 11.0);
    muted(ui, kills_row, Align2::LEFT_CENTER, "Kills");

    let mut clicked = None;
    for (i, r) in m.rounds.iter().enumerate() {
        let left = area.left() + NAMES + width * i as f32;
        let cell = Rect::from_min_size(pos2(left, area.top()), vec2(width, area.height()));
        let won = r.winner == ours;
        let in_round = || m.kills.iter().filter(|k| k.round == r.num);
        let kills = in_round()
            .filter(|k| k.killer == Some(id) && k.by_enemy())
            .count();
        let death = in_round().find(|k| k.victim == id);
        let died = death.map_or("Survived".to_owned(), |k| {
            format!("Died at {}", clock(m, r.num, k.tick))
        });
        let text = format!(
            "Round {} as {}\n{}, {}\nKills: {kills}\n{died}\nImpact: {}\nClick to watch",
            r.num,
            side_name(m.side_of(ours, r)),
            if won { "Won" } else { "Lost" },
            reason(r),
            Unit::Points.show(Some(m.points_in(id, r.num, None))),
        );
        let response = ui
            .interact(cell, ui.scope_id().with(("round", i)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        response.widget_info(|| {
            WidgetInfo::labeled(Role::Button, true, format!("Watch round {}", r.num))
        });
        if response.hovered() || response.has_focus() {
            ui.painter().rect_filled(cell, 4.0, style::HOVERED);
        }
        if response.on_hover_text(text).clicked() {
            clicked = Some(r.start_tick);
        }

        let top = if won {
            middle - BLOCK - 1.0
        } else {
            middle + 1.0
        };
        let block = Rect::from_min_size(pos2(left + 1.0, top), vec2(width - 2.0, BLOCK));
        ui.painter()
            .rect_filled(block, 3.0, style::side_color(r.winner_side));
        for dot in 0..kills {
            let x = cell.center().x + (dot as f32 - (kills as f32 - 1.0) / 2.0) * 6.0;
            ui.painter()
                .circle_filled(pos2(x, kills_row.y), 2.2, style::TEXT);
        }
        let number = pos2(cell.center().x, area.bottom());
        muted(ui, number, Align2::CENTER_BOTTOM, &r.num.to_string());
    }
    ui.horizontal(|ui| {
        for (side, text) in [(Side::T, "T won"), (Side::Ct, "CT won")] {
            let (square, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
            ui.painter()
                .rect_filled(square, 2.0, style::side_color(side));
            ui.label(style::muted(text));
        }
    });
    clicked
}
