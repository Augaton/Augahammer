Detail follows structure: what holds the roof, what brings water, power, air and light, then what people left behind.

Order, from big to small:
1. Structure: columns every 128 to 256 along long walls, beams on the ceiling from column to column, arches, niches, a step in the floor or ceiling.
2. Borders: baseboard, crown, door and window frames (`build_layout`, `add_trims`). An edge between wall and floor without trim looks unfinished.
3. Services: pipes along the ceiling and down a corner (`create_pipe`), ducts, cable trays, radiators under windows, sockets, switches near doors. They come from somewhere and go somewhere.
4. Furniture in groups: a desk has a chair, a lamp, papers, a bin. Put 3 to 7 objects together, leave free floor between the groups. Against walls and in corners first, rarely alone in the middle.
5. Traces: posters, stains, trash, a fallen chair, light under a door.
6. Air: func_dustmotes (a box of tools/toolstrigger, tied to it) in the light of a window or of a lamp, env_steam at the joint of a pipe, env_spark at a torn cable, func_precipitation over an outside. What moves draws the eye: one such place per room, where the player should look.

Rules:
- Density follows interest: rich near the point of attention, calm elsewhere. A calm wall makes the rich one visible.
- Sizes in thirds: one big object, two medium, some small. Not all the same height.
- Nothing perfectly aligned that people move by hand: turn chairs and boxes 3 to 15 degrees (`random_rotate_objects`), overlap silhouettes. Machines, lamps and columns stay aligned.
- Relief beats texture: a panel 4 deep, a frame 2 thick, a window 8 back in the wall catch light and shadow.
- Repeat a motif (the same column, the same lamp) through the map for unity; change it once where it matters.
- Props: prop_static for what never moves (cheap, takes baked light), prop_physics for the few small things to push, prop_dynamic only for animation. Check that the model allows it (`get_model_info`).
- Railings, desks, racks, frames, machines, masts: `build_object` makes them from parts at exact places, and copies them.
- Small brushes and everything decorative: `make_func_detail`. Keep the shell that touches the void as world brushes.
- Put each object with `place_object` (drop, on, against, next_to): it touches exactly. `check_placement` and `find_floating_objects` verify.
- `browse_assets` kind models shows them with their size; compare with a table (30 high) and a door (108).
