Light makes the mood and shows the way. Decide first: warm or cold, bright or dark, and the one place per room the eye must go to. That place gets two to four times the light of the rest.

Lamps:
- `hang_lamps` lights a whole room in one call, lamps and lights together: one call per room, each with its color and level. What follows is for the rest.
- Every light has a visible source: lamp prop, window, screen, fire. The light entity shows nothing by itself. `place_object` with light puts the lamp and its light together, at the right distance; by hand, put the light 8 to 16 units in front of the lamp, outside of the prop and of any brush.
- light shines around (bulb, ceiling lamp), light_spot in a cone down or along a wall: _inner_cone 30, _cone 45, pitch -90 for down, also in angles (`aim_entities` turns it). Spots under ceiling lamps give better pools of light than bulbs.
- _light is "red green blue brightness". Brightness is what arrives at 100 units and falls with the square of the distance: 100 for a corner lamp, 200 to 300 for a room lamp under 128, 400 to 800 in a hall under 256. A light_spot needs more: 1200 to 1800 under a ceiling at 224 with _inner_cone 40 and _cone 80, and a light of 100 to 160 at the same lamp for the walls and the ceiling. _quadratic_attn 1 is needed: without any attenuation a light never fades. For a soft limit use _fifty_percent_distance and _zero_percent_distance instead (128 and 512 for a room lamp).
- Most materials of lights/ are lights for the compiler too (lights/white002, lights/fluorescentcool001a): a few panels are enough to burn a room. lights/white glows and lights nothing.
- Never name a light that does not switch: each named one costs lightmaps.

Colors: close to white with a tint, never pure.
bulb 255 216 160; old bulb 254 200 130; candle or fire 255 174 80; warm tube 255 245 200; cold tube 220 240 255; daylight through a window 200 220 255; night 120 150 200; combine or lab 170 225 240; emergency accent 255 60 40.
Oppose two temperatures: warm inside against blue outside, cold corridor against a warm room. One saturated accent at most per view.

Contrast: leave shadows between lamps, but keep shapes readable: a dim light (20 to 60) without source is allowed there. Even light everywhere is the mark of a beginner. Light the end of a corridor more than its middle. Light walls, not only the floor: put lamps near walls and objects so that shadows show their relief.

Extra: point_spotlight or env_lightglow on a lamp gives it a visible glow, env_projectedtexture is expensive (one per map). Lightmap scale 16 by default, 8 or 4 on the few faces with a sharp shadow, 32 or 64 on big dark or far faces.

Check: `bake_lighting`, wait with `get_lighting_status` (fields ["baking", "last"] are enough), `set_render_mode` baked, `look_around`. Then `review_map` gives the light measured on the floors and `audit_lights` finds lamps without light.
