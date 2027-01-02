Work in stages, and look at each one before the next. A good map is one clear idea, few materials, contrast of light, and objects that tell what happens in the place.

1. Decide in one sentence: what this place is, who uses it, the time of day, the mood. Choose one point of attention per room (a machine, a window, a stair).
2. Plan on paper: list the rooms with their size and height, make important rooms higher and wider, corridors lower. Give several ways through: loops, not dead ends. Topics: scale, layout.
3. Choose 4 to 7 materials that belong together and look at them with `browse_assets`, never by name alone; make the missing ones with `create_surface`. Topics: styles, materials, facility (clean and modern), cave.
4. Build the shell in one call with `build_layout` (dry_run first): rooms, doors, windows, trims, frames, and outside when the place has an exterior.
5. Look: `look_around`; `what_is_at` names the object at a point of a view. Correct proportions now, it is cheap now and expensive later.
6. Break the boxes: columns, beams, steps, niches, pipes, borders. Topic: detail.
7. Furnish by groups that tell a story, with `browse_assets` for the models, `place_object` to set them exactly and turn them with look_yaw (the way their front looks), `build_object` for what no model gives and `create_sign` for names and directions. `build_mechanism` makes doors, lifts and trains that work. Topic: mechanisms.
8. Light last but with care: `hang_lamps` room by room, then a few accents, then contrast. `bake_lighting`, `set_render_mode` baked, `look_around`. Topic: lighting.
9. Outside, sounds (`add_ambience` room by room), reflections. Topics: outdoor, sound.
10. `check_playability` with the places that matter in points: a player reaches them, comes back, and is stuck nowhere. `review_map` and `find_floating_objects`, repair what fix says, improve what serves the idea, look again. What you judge right as it is goes in ignore or ignore_ids. Repeat until your eyes find nothing.
11. `optimize_map`, `check_leaks`, then `save_map`. Topic: optimization.

Rules that avoid most mistakes:
- Everything on the grid: 16 for walls, 8 or 4 for details, 1 only for tiny trims.
- Measure objects (`get_object_shape`, `get_model_info`) instead of guessing; put them down with `place_object` or `drop_to_surface`.
- Send many edits in one run_edit, with each for the same thing at several places; look after each stage, not after each edit.
- Change what exists rather than adding on top; undo a failed try.
