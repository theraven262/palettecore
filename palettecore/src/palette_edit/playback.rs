//! How the games switch between the palettes of a PLAYPAL over time, tic by
//! tic, so the effects can be played as they are seen. The rules follow the
//! games' source code: counters that events raise and each tic lowers,
//! turned into a palette by `first + min((count + 7) / 8, last)`.

use super::PlaypalLayout;

/// The games run 35 tics a second
pub const TICS_PER_SECOND: f64 = 35f64;
/// Tics of the normal palette before and after each animation, so that it
/// is seen starting from and returning to it
pub const LEAD_TICS: usize = 18;

/// One event of the game, with what it depends on
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Animation {
    /// Taking `amount` damage (1 to 100)
    Damage { amount: u32 },
    /// Picking up `items` items at once
    Pickup { items: u32 },
    /// Doom's berserk pack: red that fades out over about 22 seconds
    Berserk,
    /// Doom's radiation suit with `seconds` left: green, blinking in the
    /// last 128 tics
    RadiationSuit { seconds: u32 },
    /// Hexen: being poisoned by `amount` (1 to 100)
    Poison { amount: u32 },
    /// Hexen: being killed by ice after `damage`; the ice palette stays
    /// until the player respawns, here after three seconds
    Frozen { damage: u32 },
    /// Hexen: the Cleric firing the Wraithverge
    Wraithverge,
    /// Hexen: the Mage firing the Bloodscourge
    Bloodscourge,
}

const BONUS_ADD: u32 = 6;
const COUNT_LIMIT: u32 = 100;
const BERSERK_TICS: u32 = 12 * 64;
const RADIATION_BLINK_TICS: u32 = 4 * 32;
const FROZEN_TICS: usize = 3 * 35;

/// The palette a counter shows: `first + min((count + 7) / 8, count of
/// palettes − 1)`, or None when the counter is 0
fn get_counted(count: u32, first: usize, palettes: u32) -> Option<usize> {
    (count > 0).then(|| first + ((count + 7) >> 3).min(palettes - 1) as usize)
}

impl Animation {
    /// The animations of a layout, with their usual settings
    pub fn create_all(layout: PlaypalLayout) -> Vec<Animation> {
        match layout {
            PlaypalLayout::Doom => vec![
                Animation::Damage { amount: 20 },
                Animation::Pickup { items: 1 },
                Animation::Berserk,
                Animation::RadiationSuit { seconds: 5 },
            ],
            PlaypalLayout::Hexen => vec![
                Animation::Damage { amount: 20 },
                Animation::Pickup { items: 1 },
                Animation::Poison { amount: 20 },
                Animation::Frozen { damage: 20 },
                Animation::Wraithverge,
                Animation::Bloodscourge,
            ],
        }
    }

    pub fn get_name(self) -> &'static str {
        match self {
            Animation::Damage { .. } => "Damage",
            Animation::Pickup { .. } => "Pickup",
            Animation::Berserk => "Berserk",
            Animation::RadiationSuit { .. } => "Radiation suit running out",
            Animation::Poison { .. } => "Poison",
            Animation::Frozen { .. } => "Frozen",
            Animation::Wraithverge => "Wraithverge",
            Animation::Bloodscourge => "Bloodscourge",
        }
    }

    /// The palette shown on each tic, starting and ending with the normal
    /// palette
    pub fn create_frames(self) -> Vec<usize> {
        let mut frames = vec![0; LEAD_TICS];
        match self {
            Animation::Damage { amount } => {
                let mut count = amount.clamp(1, COUNT_LIMIT);
                while let Some(palette) = get_counted(count, 1, 8) {
                    frames.push(palette);
                    count -= 1;
                }
            }
            Animation::Pickup { items } => {
                let mut count = BONUS_ADD * items.max(1);
                while let Some(palette) = get_counted(count, 9, 4) {
                    frames.push(palette);
                    count -= 1;
                }
            }
            Animation::Berserk => {
                // The power counts up from 1; the red count follows it down,
                // and the pickup's bonus count is hidden under the red
                for strength in 1..BERSERK_TICS {
                    let count = 12 - (strength >> 6);
                    frames.extend(get_counted(count, 1, 8));
                }
            }
            Animation::RadiationSuit { seconds } => {
                for left in (1..=seconds.max(1) * 35).rev() {
                    let shown = left > RADIATION_BLINK_TICS || left & 8 != 0;
                    frames.push(if shown { 13 } else { 0 });
                }
            }
            Animation::Poison { amount } => {
                // Lowered by 5 on every 16th tic of the level
                let mut count = amount.clamp(1, COUNT_LIMIT) as i32;
                let mut tic = 1;
                while let Some(palette) = get_counted(count.max(0) as u32, 13, 8) {
                    frames.push(palette);
                    if tic % 16 == 0 {
                        count -= 5;
                    }
                    tic += 1;
                }
            }
            Animation::Frozen { damage } => {
                let mut count = damage.clamp(1, COUNT_LIMIT);
                while let Some(palette) = get_counted(count, 1, 8) {
                    frames.push(palette);
                    count -= 1;
                }
                frames.extend([21; FROZEN_TICS]);
            }
            Animation::Wraithverge => {
                frames.extend([22; 6]);
                frames.extend([23; 2]);
                frames.extend([24; 2]);
            }
            Animation::Bloodscourge => {
                frames.extend([25; 4]);
                frames.extend([26; 2]);
                frames.extend([27; 2]);
            }
        }
        frames.extend([0; LEAD_TICS]);
        frames
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get_played(animation: Animation) -> Vec<usize> {
        let frames = animation.create_frames();
        assert!(frames[..LEAD_TICS].iter().chain(&frames[frames.len() - LEAD_TICS..]).all(|palette| *palette == 0));
        frames[LEAD_TICS..frames.len() - LEAD_TICS].to_vec()
    }

    /// Runs of equal palettes as (palette, tics)
    fn get_runs(frames: &[usize]) -> Vec<(usize, usize)> {
        let mut runs: Vec<(usize, usize)> = vec![];
        for palette in frames {
            match runs.last_mut() {
                Some((last, tics)) if last == palette => *tics += 1,
                _ => runs.push((*palette, 1)),
            }
        }
        runs
    }

    #[test]
    fn damage_counts_down_through_the_red_palettes() {
        assert_eq!(get_runs(&get_played(Animation::Damage { amount: 20 })), [(4, 4), (3, 8), (2, 8)]);
        let full = get_played(Animation::Damage { amount: 1000 });
        assert_eq!(full.len(), 100);
        assert_eq!(get_runs(&full)[0], (8, 52));
        assert!(!full.contains(&1));
    }

    #[test]
    fn pickups_show_from_the_second_bonus_palette() {
        assert_eq!(get_runs(&get_played(Animation::Pickup { items: 1 })), [(10, 6)]);
        assert_eq!(get_runs(&get_played(Animation::Pickup { items: 2 })), [(11, 4), (10, 8)]);
    }

    #[test]
    fn the_radiation_suit_blinks_at_the_end() {
        let played = get_played(Animation::RadiationSuit { seconds: 5 });
        assert_eq!(played.len(), 175);
        // Over 128 tics left it shows; then only while bit 3 of the tics
        // left is set: off at 128, on from 127 to 120, and so on
        let runs = get_runs(&played);
        assert_eq!(runs[..4], [(13, 47), (0, 1), (13, 8), (0, 8)]);
        assert_eq!(runs[runs.len() - 2..], [(13, 8), (0, 7)]);
    }

    #[test]
    fn hexen_weapons_flash_their_palettes() {
        assert_eq!(get_runs(&get_played(Animation::Wraithverge)), [(22, 6), (23, 2), (24, 2)]);
        assert_eq!(get_runs(&get_played(Animation::Bloodscourge)), [(25, 4), (26, 2), (27, 2)]);
    }

    #[test]
    fn poison_fades_by_five_every_sixteen_tics() {
        assert_eq!(get_runs(&get_played(Animation::Poison { amount: 20 })), [(16, 16), (15, 32), (14, 16)]);
    }

    #[test]
    fn berserk_fades_out_from_the_third_red_palette() {
        let runs = get_runs(&get_played(Animation::Berserk));
        assert_eq!(runs, [(3, 4 * 64 - 1), (2, 8 * 64)]);
    }
}
