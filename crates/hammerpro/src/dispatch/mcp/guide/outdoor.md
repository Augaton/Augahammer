Sky and sun:
- `build_layout` with outside makes the building, its facades, its roof, the ground and the sky in one call. Ask for more air than you need: 512 to 1024 units around the building, and the sky 256 above the roof or more.
- Its terrain raises hills around a flat yard and hides the far walls: give a blend material (nature/blend...) as ground, the yard shows its first layer and the second one covers the hills, without a seam; put the side of the street in open. The group_id of the answer stands for all the tiles in ids and solid_ids: `sprinkle` for plants, `paint_displacement_slope` for bare slopes. Players climb slopes up to 45 degrees: hills higher than two thirds of the distance from the yard to the far wall stop them. Around a building that exists already: `generate_terrain` with around.
- tools/toolsskybox only closes the top and the far sides; it must not touch rooms. Put it well above the roofs.
- One light_environment in the map. _light is the sun, _ambient the shadow side: day 255 245 225 400 and 150 180 220 120; evening 255 190 120 300 and 110 120 170 80; dusk 255 140 80 420 and 80 105 170 220 at pitch -14; overcast 200 210 225 150 and 170 185 205 200; night 120 150 200 30 and 40 55 90 15. The pitch key is negative: -35 to -55 gives nice shadows, -90 is flat noon. SunSpreadAngle 0 for sharp shadows, 5 and more for soft ones.
- Match the sky: `set_map_properties` skyname. The sun of the picture, the yaw of light_environment and env_sun agree. env_sun uses the same angles with use_angles 1.
- shadow_control gives the same direction to the shadows of moving props. Its pitch goes down when it is positive: angles 50 120 0 for a light with pitch -50 and yaw 120.

Ground: `create_displacements` on a big brush, then `generate_terrain` or `paint_displacement`; a blend material (nature/blend...) and `paint_displacement` alpha for paths. Never a flat endless plane: raise the borders, dig the paths, hide the limits behind rocks, buildings or fences. Plants by `sprinkle` in a box (min, max) with several models, sizes and spacing, in groups with clearings, not evenly. `create_road` for roads, `create_roadside` for their borders.

Facades: base, repeated floors, roof edge. Windows set back by 8 with a frame and a sill, some lit from inside at night, doors with a step, gutters, pipes, air conditioners, balconies. A flat roof needs a parapet of 32 to 48.

Fog: env_fog_controller with fogcolor close to the sky at the horizon, start 512 to 1024, end 8000 and more, fogmaxdensity 0.3 to 0.7. It gives depth. The sky_camera has the same fog. `preview_fog` shows it.

3D skybox: a closed sky room away from the map with a sky_camera, everything at 1/16. It continues the terrain, hills and buildings beyond the walls. It starts where the map stops, and nothing in it touches the playable part. It is always drawn whole: few shapes, its brushes in func_detail. Models keep their size and would look 16 times larger: take models/props_skybox/ or names with _skybox, or prop_dynamic with modelscale 0.0625. The sky_camera stands for the point 0 0 0 of the map. No light entities with names.

Limits the players accept: walls, fences with a view behind, water, cliffs, collapsed streets; then tools/toolsplayerclip above.
