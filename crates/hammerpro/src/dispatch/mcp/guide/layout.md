The plan makes the map, before any texture.

- Start from uses: each room has a job, and its neighbours follow from it (a kitchen near the dining room, storage near the loading door).
- Vary the volumes: a low corridor before a high hall makes the hall feel huge. Never give all rooms one height.
- Vary the levels: a platform, three steps, a pit, a balcony over the hall. A view from above or below is worth three rooms.
- Make loops: at least two ways into every important room, a short risky one and a long safe one. A dead end needs a reward.
- Show the goal early: a window, a gap or a balcony lets one see the next place before reaching it.
- Offset the doors: facing doors in a line show the whole map at once, cost frames and kill surprise. An L or a corner between big rooms also helps visibility.
- Avoid the pure box: cut corners (chamfer), an L shape from two overlapping rooms, a niche, a pillar line that makes a side aisle.
- Orientation: each area has its own landmark, color of light or floor, so that players say "the red room".
- Many players (roleplay, TTT): corridors 128 or more, spawn room for everyone (info_player_start every 48), no single door that can be blocked.

`build_layout` in practice: give the air of each room, leave 16 between neighbours (a room to x 512, the next from x 528). Overlapping boxes make L and T shapes. Put doors with at so that they do not face each other. kind full removes the wall between two rooms, a doorway with width 128 to 256 and arch makes a passage. ceiling sky makes a courtyard: give it walls of 256 or more. Set chamfer 32 to 64 for halls. Run it with dry_run, read the notes, then build. Stairs between two levels: `create_stairs` in the lower room or through a hatch.
