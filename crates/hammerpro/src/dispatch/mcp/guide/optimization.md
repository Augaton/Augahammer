The compiler cuts the space in leaves along world brushes and decides which leaf can see which one. A player pays for everything in the leaves seen from where they stand, even behind a wall.

- Seal the map: world brushes all around, no entity outside. `check_leaks` first; with a leak nothing below works. Never seal with func_detail, props, displacements, water or a box of sky around the map (it hides leaks and makes the game draw everything).
- World brushes: only walls, floors, ceilings and big blocks that hide something. Everything small, round or decorative becomes func_detail (`make_func_detail`, `suggest_func_detail`). What really hides a view must stay world.
- Leaves are also cut every 1024 units on x and y.
- Design for it: corners between big rooms, offset doors, walls between outdoor areas. This gains more than any tool afterwards.
- Areaportals in doors and narrow openings between areas (`suggest_areaportals`, `check_areaportals`): they close with the door.
- Hint brushes (hint on the cutting face, skip on the others) above low walls, on roofs and at corners: `suggest_hint_brushes` measures them. The number of portals is not a score: what counts is what one sees from each place.
- func_viscluster groups leaves that all see each other anyway, in one big open space, to compile faster. Around the whole map it makes the game draw too much.
- nodraw on faces never seen. Lightmap scale higher on big plain faces.
- Props: fade distances on small ones (`set_max_distance`), prop_static before all others. Keep prop_physics under about 100. Transparent and reflective materials stacked in depth are slow.
- env_cubemap: one per room with metal, glass or tiles (`suggest_cubemaps`).
- `optimize_map` runs all checks and applies the safe repairs; `analyze_visibility` shows the worst places.
In the game: mat_wireframe 1 shows what is drawn behind walls, mat_leafvis 1 the leaf one stands in, r_lockpvs 1 freezes what is drawn while one walks away, +showbudget where the time goes.
