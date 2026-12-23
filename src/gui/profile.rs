//! One player over all matches: how good, what holds them back, and since when.

use eframe::egui::{
    Align, Align2, ComboBox, FontId, Frame, Layout, Margin, Rect, ScrollArea, Sense, Stroke, Ui,
    WidgetInfo, accesskit::Role, containers::menu::MenuButton, pos2, vec2,
};

use super::{
    detail::{Tile, tile_row},
    progress,
    stats::{AIM, AIM_SCORE, IMPACT, UTILITY_SCORE, Unit, judge, mean, out_of},
    style::{self, muted},
    table::{Cell, Column, Row, Table, table},
    text::{age, clock, map_name, score, side_name},
};
use crate::{
    career::{Habit, clutches, habits, kast, total_aim},
    model::{PlayerStats, Ratio, SideAim},
    rating::{self, Rank},
    store::Saved,
    zones::place_name,
};

const KAST: &str = "Rounds where you got a kill or an assist, survived, or were traded.";
/// Habits listed, the most expensive first.
const HABITS: usize = 6;
/// Fewer clutches than this say nothing.
const ENOUGH: u32 = 5;

type Game<'a> = (&'a Saved, &'a PlayerStats);

pub fn pick_rank(ui: &mut Ui, rank: &mut Rank) {
    let label = ui.label(muted("Compare aim with"));
    ComboBox::from_id_salt("rank")
        .selected_text(rank.name())
        .width(150.0)
        .height(320.0)
        .show_ui(ui, |ui| {
            for r in Rank::ALL {
                ui.selectable_value(rank, r, r.name());
            }
        })
        .response
        .labelled_by(label.id);
}

/// `games` are the player's matches, newest first. Returns the match and tick
/// to watch.
pub fn show(ui: &mut Ui, games: &[&Saved], me: u64, rank: Rank) -> Option<(usize, i32)> {
    let games: Vec<Game> = games
        .iter()
        .filter_map(|&g| Some((g, g.result.players().find(|p| p.steam_id == me)?)))
        .collect();
    let aim = total_aim(games.iter().map(|(_, p)| *p));
    ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            tile_row(ui, &tiles(&games, aim.as_ref(), rank));
            ui.add_space(14.0);
            if let Some(aim) = &aim {
                style::card(ui, "Your aim on the rank ladder", |ui| {
                    ladder(ui, aim, rank);
                });
            }
            let columns = if ui.available_width() > 760.0 { 2 } else { 1 };
            ui.columns(columns, |uis| {
                clutch_table(&mut uis[0], &games);
                results(&mut uis[columns - 1], &games);
            });
            let watch = style::card(ui, "Where you keep dying", |ui| mistakes(ui, &games, me));
            ui.label(style::heading("Over time", 17.0));
            progress::show(ui, &games);
            watch
        })
        .inner
}

fn add(a: Ratio, b: Ratio) -> Ratio {
    Ratio {
        good: a.good + b.good,
        all: a.all + b.all,
    }
}

fn sum(games: &[Game], get: impl Fn(&Game) -> Ratio) -> Ratio {
    games.iter().map(get).fold(Ratio::default(), add)
}

/// Longer matches count more.
fn per_round(games: &[Game], get: impl Fn(&Game) -> f32) -> Option<f32> {
    let rounds = |g: &Game| g.0.result.rounds.len() as f32;
    let all: f32 = games.iter().map(rounds).sum();
    (all > 0.0).then(|| games.iter().map(|g| get(g) * rounds(g)).sum::<f32>() / all)
}

fn adr(games: &[Game]) -> Option<f32> {
    per_round(games, |(_, p)| p.adr)
}

fn impact(games: &[Game]) -> Option<f32> {
    let points = |(g, p): &Game| g.result.points_per_round(p.steam_id, None, None);
    per_round(games, |g| points(g).unwrap_or(0.0))
}

fn utility(games: &[Game]) -> Option<f32> {
    mean(games.iter().map(|(g, p)| rating::utility(&g.result, p).0))
}

fn total_kast(games: &[Game]) -> Ratio {
    sum(games, |(g, p)| kast(&g.result, p.steam_id))
}

fn tiles(games: &[Game], aim: Option<&SideAim>, rank: Rank) -> [Tile; 7] {
    let result = |(g, p): &Game| score(&g.result, Some(p.steam_id));
    let won = games.iter().filter(|g| result(g)[0] > result(g)[1]).count();
    let kills: i32 = games.iter().map(|(_, p)| p.kills).sum();
    let deaths: i32 = games.iter().map(|(_, p)| p.deaths).sum();
    let rounds: usize = games.iter().map(|(g, _)| g.result.rounds.len()).sum();
    let aim = aim.map(rating::aim);
    let kast = total_kast(games);
    let tile = |name, hint, value: String, below: String| Tile {
        name,
        hint,
        value,
        below,
        color: style::TEXT,
    };
    [
        Tile {
            color: judge(aim, Some(rank.aim_score()), Some(true)),
            ..tile(
                "Aim score",
                AIM_SCORE,
                Unit::Score.show(aim),
                format!("{} {:.0}", rank.short(), rank.aim_score()),
            )
        },
        tile(
            "Utility score",
            UTILITY_SCORE,
            Unit::Score.show(utility(games)),
            "average player 50".to_owned(),
        ),
        tile(
            "K/D",
            "Kills per death",
            format!("{:.2}", kills as f32 / deaths.max(1) as f32),
            format!("{kills} / {deaths}"),
        ),
        tile(
            "ADR",
            "Average damage per round",
            Unit::Count.show(adr(games).map(|v| (v * 10.0).round() / 10.0)),
            format!("{rounds} rounds"),
        ),
        tile(
            "Impact",
            IMPACT,
            Unit::Points.show(impact(games)),
            "per round".to_owned(),
        ),
        tile(
            "KAST",
            KAST,
            Unit::Percent.show(kast.percent()),
            out_of(kast),
        ),
        tile(
            "Matches won",
            "Draws count as not won",
            format!("{won} of {}", games.len()),
            Unit::Percent.show(
                Ratio {
                    good: won as u32,
                    all: games.len() as u32,
                }
                .percent(),
            ),
        ),
    ]
}

/// A line for every aim stat, with the Premier ranks as steps and a dot where
/// the player stands.
fn ladder(ui: &mut Ui, aim: &SideAim, rank: Rank) {
    const HEAD: f32 = 26.0;
    const ROW: f32 = 34.0;
    const NAMES: f32 = 160.0;
    const VALUES: f32 = 80.0;
    const RANK: f32 = 130.0;

    let score = rating::aim(aim);
    let premier = Rank::PREMIER;
    let mut rows = vec![(
        "Aim score",
        AIM_SCORE,
        Unit::Score,
        Some(score),
        rank.aim_score(),
        rating::step(premier.map(Rank::aim_score), score),
        true,
    )];
    let mut ahead: Vec<(&str, f32)> = Vec::new();
    for (i, stat) in AIM.iter().enumerate() {
        let value = (stat.get)(aim).0;
        let higher = stat.higher == Some(true);
        let up = |v: f32| if higher { v } else { -v };
        let step = rating::step(premier.map(|r| up(r.aim()[i])), up(value.unwrap_or(0.0)));
        rows.push((
            stat.name,
            stat.hint,
            stat.unit,
            value,
            rank.aim()[i],
            step,
            higher,
        ));
        ahead.extend(value.map(|v| (stat.name, rank.ahead(i, v))));
    }
    ahead.sort_by(|a, b| b.1.total_cmp(&a.1));
    if let (Some(best), Some(worst)) = (ahead.first(), ahead.last()) {
        let (best, worst) = (best.0.to_lowercase(), worst.0.to_lowercase());
        let text = format!("Your best is {best}, your weakest {worst}.");
        ui.label(style::heading(&text, 15.0));
    }
    ui.add_space(4.0);

    let size = vec2(ui.available_width(), HEAD + ROW * rows.len() as f32);
    let (area, _) = ui.allocate_exact_size(size, Sense::hover());
    let left = area.left() + NAMES + VALUES + 16.0;
    let right = area.right() - RANK;
    // Half a step of room on both sides, for players outside of all ranks.
    let x = |step: f32| left + (right - left) * (step + 0.75) / (premier.len() as f32 + 0.5);
    let font = |size| FontId::proportional(size);
    let paint = |ui: &Ui, at, align, text: &str, size, color| {
        ui.painter().text(at, align, text, font(size), color);
    };
    let head = area.top() + HEAD / 2.0 - 4.0;
    let middle = Align2::CENTER_CENTER;
    for (i, r) in premier.into_iter().enumerate() {
        let chosen = r == rank;
        let color = if chosen { style::TEXT } else { style::MUTED };
        if chosen {
            let column =
                Rect::from_x_y_ranges(x(i as f32) - 30.0..=x(i as f32) + 30.0, area.y_range());
            ui.painter().rect_filled(column, 6.0, style::RAISED);
        }
        paint(ui, pos2(x(i as f32), head), middle, r.short(), 12.0, color);
    }
    let at = pos2(area.right(), head);
    paint(ui, at, Align2::RIGHT_CENTER, rank.name(), 12.0, style::TEXT);
    for (i, (name, hint, unit, value, average, step, higher)) in rows.into_iter().enumerate() {
        let row = Rect::from_min_size(
            pos2(area.left(), area.top() + HEAD + ROW * i as f32),
            vec2(area.width(), ROW),
        );
        let y = row.center().y;
        let text = unit.show(value);
        let color = judge(value, Some(average), Some(higher));
        paint(
            ui,
            pos2(row.left(), y),
            Align2::LEFT_CENTER,
            name,
            13.5,
            style::TEXT,
        );
        let at = pos2(area.left() + NAMES + VALUES, y);
        ui.painter()
            .text(at, Align2::RIGHT_CENTER, &text, style::bold(15.0), color);
        let line = Stroke::new(2.0, style::HOVERED);
        ui.painter().hline(x(-0.5)..=x(3.5), y, line);
        for step in 0..premier.len() {
            let at = pos2(x(step as f32), y);
            ui.painter().circle_filled(at, 3.5, style::MUTED);
        }
        if value.is_some() {
            let ring = Stroke::new(2.0, style::CARD);
            ui.painter()
                .circle(pos2(x(step), y), 7.0, style::ACCENT, ring);
        }
        let average = unit.show(Some(average));
        let at = pos2(area.right(), y);
        paint(ui, at, Align2::RIGHT_CENTER, &average, 13.5, style::MUTED);

        let response = ui.interact(row, ui.scope_id().with(("ladder", i)), Sense::hover());
        response.widget_info(|| {
            let text = format!("{name}: {text}, {} {average}", rank.name());
            WidgetInfo::labeled(Role::Label, true, text)
        });
        response.on_hover_text(hint);
    }
    ui.label(muted(
        "Averages of 5v5 players from Leetify. Counter-strafing and spray accuracy are almost \
         the same in every rank, so a small change moves those dots a lot.",
    ));
}

fn small_table(ui: &mut Ui, title: &str, columns: &[Column], rows: &[Row]) {
    let look = Table {
        id: title,
        title,
        pill: None,
        name_width: 170.0,
        clickable: false,
    };
    ScrollArea::horizontal()
        .id_salt(title)
        .show(ui, |ui| table(ui, &look, columns, rows));
}

fn clutch_table(ui: &mut Ui, games: &[Game]) {
    let all: Vec<_> = games
        .iter()
        .map(|(g, p)| clutches(&g.result, p.steam_id))
        .collect();
    let mut rows = Vec::new();
    for i in 0..5 {
        let clutch = all.iter().map(|c| c[i]).fold(Ratio::default(), add);
        if clutch.all == 0 {
            continue;
        }
        let share = clutch.percent().unwrap_or(0.0);
        rows.push(Row {
            name: format!("1 against {}", i + 1),
            hint: "",
            strip: None,
            selected: false,
            cells: vec![
                Cell::plain(clutch.good.to_string()),
                Cell::plain((clutch.all - clutch.good).to_string()),
                Cell {
                    bar: share / 100.0,
                    color: if clutch.all < ENOUGH {
                        style::MUTED
                    } else {
                        style::TEXT
                    },
                    ..Cell::plain(Unit::Percent.show(Some(share)))
                },
            ],
        });
    }
    let columns = [
        ("Won", "Rounds your team won"),
        (
            "Lost",
            "Rounds your team lost, also when you saved your weapon",
        ),
        ("Win rate", "Gray when there were fewer than 5"),
    ];
    let columns = columns.map(|(name, hint)| Column { name, hint });
    small_table(ui, "Last one alive", &columns, &rows);
    if rows.is_empty() {
        ui.label("You were never the last one alive.");
    }
}

/// Name, explanation, unit and value over some matches.
type Compared = (&'static str, &'static str, Unit, fn(&[Game]) -> Option<f32>);

const COMPARED: [Compared; 7] = [
    ("Aim score", AIM_SCORE, Unit::Score, |games| {
        let aim = total_aim(games.iter().map(|(_, p)| *p))?;
        Some(rating::aim(&aim))
    }),
    ("Utility score", UTILITY_SCORE, Unit::Score, utility),
    ("ADR", "Average damage per round", Unit::Count, |games| {
        adr(games).map(f32::round)
    }),
    ("KAST", KAST, Unit::Percent, |games| {
        total_kast(games).percent()
    }),
    (
        "Opening duels won",
        "Rounds with your first kill, out of those with your first kill or first death.",
        Unit::Percent,
        |games| sum(games, |(_, p)| p.opening_duels).percent(),
    ),
    (
        "Teammates traded",
        "Teammates who died a short walk from you and whose killer you killed within 5 seconds.",
        Unit::Percent,
        |games| sum(games, |(_, p)| p.trade_kills).percent(),
    ),
    (
        "Died with grenades",
        "Deaths with at least one unused grenade.",
        Unit::Percent,
        |games| sum(games, |(_, p)| p.utility.died_with_utility).percent(),
    ),
];

fn results(ui: &mut Ui, games: &[Game]) {
    let ahead = |(g, p): &&Game| {
        let [us, them] = score(&g.result, Some(p.steam_id));
        us.cmp(&them)
    };
    let with = |result| -> Vec<Game> {
        games
            .iter()
            .filter(|g| ahead(g) == result)
            .copied()
            .collect()
    };
    let (won, lost) = (
        with(std::cmp::Ordering::Greater),
        with(std::cmp::Ordering::Less),
    );
    if won.is_empty() || lost.is_empty() {
        style::card(ui, "Wins against losses", |ui| {
            ui.label("This needs at least one match that you won and one that you lost.");
        });
        return;
    }
    let rows = COMPARED.map(|(name, hint, unit, get)| {
        let (won, lost) = (get(&won), get(&lost));
        let higher = Some(name != "Died with grenades");
        let cell = |value, other| Cell {
            color: judge(value, other, higher),
            ..Cell::plain(unit.show(value))
        };
        Row {
            name: name.to_owned(),
            hint,
            strip: None,
            selected: false,
            cells: vec![cell(won, lost), cell(lost, won)],
        }
    });
    let columns = [
        ("Wins", "Your average in matches you won"),
        ("Losses", "Your average in matches you lost"),
    ];
    let columns = columns.map(|(name, hint)| Column { name, hint });
    let title = format!("{} won, {} lost", won.len(), lost.len());
    small_table(ui, &title, &columns, &rows);
    if won.len().min(lost.len()) < 10 {
        ui.label(muted(
            "Only a hint so far. It says more from about 10 wins and 10 losses.",
        ));
        ui.add_space(10.0);
    }
}

fn mistakes(ui: &mut Ui, games: &[Game], me: u64) -> Option<(usize, i32)> {
    let habits = habits(games.iter().map(|(g, _)| &g.result), me);
    ui.label(muted(
        "Places where you died in two matches or more, and at least as often as you got a \
         kill. The number is how many rounds of win chance those deaths cost.",
    ));
    if habits.is_empty() {
        ui.label("Nothing repeats itself yet.");
    }
    let mut watch = None;
    for habit in habits.iter().take(HABITS) {
        Frame::new()
            .fill(style::RAISED)
            .corner_radius(8)
            .inner_margin(Margin::symmetric(12, 9))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.set_width(ui.available_width());
                    let (rect, _) = ui.allocate_exact_size(vec2(96.0, 38.0), Sense::hover());
                    let rounds = format!("{:.1} rounds", habit.cost() / 100.0);
                    let color = style::TEXT;
                    ui.painter().rect_filled(rect, 6.0, style::tint(style::BAD));
                    let font = style::bold(14.0);
                    style::paint_text(ui, rect, Align2::CENTER_CENTER, &rounds, font, color);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.set_max_width(ui.available_width() - 110.0);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let place = place_name(habit.place);
                        let side = side_name(habit.side);
                        let name = format!("{}, {place} as {side}", map_name(habit.map));
                        ui.label(style::heading(&name, 15.0));
                        ui.label(muted(&summary(habit)));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        MenuButton::from_button(style::primary("Watch")).ui(ui, |ui| {
                            watch = watch.or(deaths(ui, games, habit));
                        });
                    });
                });
            });
    }
    watch
}

fn summary(habit: &Habit) -> String {
    let deaths = habit.deaths.len();
    let untraded = habit.count(|k| k.traded_by.is_none());
    let unused = habit.count(|k| !k.unused.is_empty());
    let mut parts = vec![
        format!(
            "{deaths} deaths and {} kills in {} matches",
            habit.kills,
            habit.games()
        ),
        format!("{untraded} not traded"),
    ];
    if unused > 0 {
        parts.push(format!("{unused} with unused grenades"));
    }
    parts.join(" · ")
}

/// Every death of a habit, to pick one for the replay.
fn deaths(ui: &mut Ui, games: &[Game], habit: &Habit) -> Option<(usize, i32)> {
    let mut watch = None;
    ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
        for death in &habit.deaths {
            let (game, k) = (games[death.game].0, death.kill);
            let text = format!(
                "{:.0} %, round {} at {}, {}",
                // Adding zero turns -0 into 0.
                death.cost.round() + 0.0,
                k.round,
                clock(&game.result, k.round, k.tick),
                age(game.file_time)
            );
            if ui.button(text).clicked() {
                watch = Some((death.game, k.tick));
            }
        }
    });
    watch
}
