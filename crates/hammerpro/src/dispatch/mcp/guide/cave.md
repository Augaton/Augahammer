A cavern that does not look like a box: one call of `build_layout` with a room that has cave.

- Size: a cave that impresses is 2000 to 5000 long, 1500 to 3000 wide and high. Give the whole room box, the rock grows inward from it: depth is how far it comes in (a tenth to a fifth of the height), roughness how broken it is, stalactites how many hang. Tile 256 for a small cave, 384 or 512 for a large one: fewer tiles, coarser rock. The group_id of the answer stands for the whole rock in ids and solid_ids, for `sprinkle` (loose stones) or `paint_displacement_slope`.
- Material: a blend of rock and dirt such as `nature/blendrockdirt_tunnel03a`. Rock with $seamless_scale lies on steep faces without stretching; an ordinary texture stretches on walls.
- Rooms that touch or enter the cave keep their opening free: put a door or a passage at the same place on both, the rock stays away from it. clear keeps other boxes free, like the way of a cable car or of a train.
- mounds raise the ground where something must stand: an island, the foot of a pylon, a landing. at is the top.
- Water: one brush over the whole cave with a water material, its top lower than the landings, and a dark bottom. Deep and black is better than blue.

Scale is told by objects of a known size: a railing, a lamp, a door lit far away. Put the building in the rock, not in front of it: a facade with a concrete frame, big letters, a landing with a railing, and the rock that closes around it. Something crosses the emptiness: cables, a footbridge, pipes, pylons (`build_object` lattice with a width of 130 at the foot and 90 at the top, on a concrete block).

Light: the cave stays dark and blue, the building is bright. Two or three wide lights without fixture in the air, 96 122 165 with brightness 30 to 50, _fifty_percent_distance 1300 and _zero_percent_distance 2500, keep the shape of the rock readable. Floodlights at the foot of the facade and of the pylons graze the rock, 900 to 1300. Warm on the side of the arrival, cold on the side of the goal. A faint teal above the water, 70 170 180 with 60. Red blinking lamps at the top of pylons.

Fog: env_fog_controller dark blue, 14 20 28, start 1200, end 7000, maximum 0.6. Dust or mist (env_smokestack or a particle system) near the lamps only.

Cost: a cave is seen whole, so everything in it is drawn together. Keep the rooms behind doors, props with a fade distance, lightmap scale 32 on the rock. tools/toolsnodraw hull behind the rock closes the map; nothing else may touch the void.

Sound: a deep cave wind in env_soundscape, drops near the water, a hum near machines.
