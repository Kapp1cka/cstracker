use super::*;

type CauseRow = (Option<Cause>, &'static str, &'static str);

const CAUSES: &[CauseRow] = &[
    (
        Some(Cause::Fight),
        "Fights",
        "Damage and kills, minus damage taken and deaths.",
    ),
    (
        Some(Cause::Trade),
        "Trades",
        "Kills that avenged a teammate within 5.25 seconds, minus deaths to such kills. \
            The avenged teammate gets a share.",
    ),
    (
        Some(Cause::Flash),
        "Flash assists",
        "A quarter of a kill for whoever blinded the victim.",
    ),
    (
        Some(Cause::Bomb),
        "Bomb",
        "Plants, defuses and explosions. Defuses and explosions are split among the team.",
    ),
    (
        Some(Cause::Clock),
        "Time running out",
        "Split among everyone who survived the round.",
    ),
    (None, "Total", "All of the above."),
];

pub fn impact(ui: &mut Ui, m: &Match, player: &PlayerStats) {
    ui.label(muted(IMPACT));
    if !knows_map(&m.map) {
        ui.label("The win chance model never saw this map, so this is a rough guess.");
    } else if m.is_wingman() {
        ui.label("The win chance model learned from 5v5 matches, so this is a rough guess.");
    }
    ui.add_space(6.0);
    let rows: Vec<Row> = CAUSES
        .iter()
        .map(|(cause, name, hint)| {
            let cells = [None, Some(Side::T), Some(Side::Ct)].map(|side| {
                let points = m.points_per_round(player.steam_id, side, *cause);
                let color = match points {
                    Some(p) if p >= 0.05 => style::GOOD,
                    Some(p) if p <= -0.05 => style::BAD,
                    _ => style::TEXT,
                };
                Cell {
                    color,
                    ..Cell::plain(Unit::Points.show(points))
                }
            });
            Row {
                name: (*name).to_owned(),
                hint,
                strip: None,
                selected: false,
                cells: cells.into(),
            }
        })
        .collect();
    stat_table(ui, "Per round", &["Match", "As T", "As CT"], &rows);
    ui.add_space(6.0);
    style::card(ui, "Round by round", |ui| impact_chart(ui, m, player));
}
