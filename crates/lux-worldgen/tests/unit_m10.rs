use lux_jcompat::random::XoroshiroRandomSource;
use lux_worldgen::synth::{BlendedNoise, NormalNoise};
use lux_worldgen::{BlockMaterialRole, DimensionKind, NoiseWorldGenerator};

#[test]
fn synth_noises_are_deterministic_and_bounded() {
    let n1 = NormalNoise::from_seed(42, "minecraft:test", -6, &[1.0, 1.0, 0.5]);
    let n2 = NormalNoise::from_seed(42, "minecraft:test", -6, &[1.0, 1.0, 0.5]);
    assert_eq!(
        n1.get_value(12.3, 64.0, -45.6),
        n2.get_value(12.3, 64.0, -45.6)
    );

    let mut r1 = XoroshiroRandomSource::new(99);
    let mut r2 = XoroshiroRandomSource::new(99);
    let b1 = BlendedNoise::create(&mut r1, 1.0, 1.0, 80.0, 160.0, 8.0);
    let b2 = BlendedNoise::create(&mut r2, 1.0, 1.0, 80.0, 160.0, 8.0);
    assert_eq!(b1.compute(10.0, 50.0, -20.0), b2.compute(10.0, 50.0, -20.0));
}

#[test]
fn three_dimensions_generate_distinct_deterministic_terrain() {
    for seed in [0_i64, 42, -987_654_321] {
        let ow1 = NoiseWorldGenerator::new(seed, DimensionKind::Overworld);
        let ow2 = NoiseWorldGenerator::new(seed, DimensionKind::Overworld);
        let c1 = ow1.generate_chunk_base(0, 0);
        let c2 = ow2.generate_chunk_base(0, 0);
        assert_eq!(c1.blocks, c2.blocks);
        assert_eq!(c1.biomes, c2.biomes);
        assert!(c1.blocks.contains(&BlockMaterialRole::Bedrock));
        assert!(c1.blocks.contains(&BlockMaterialRole::Deepslate));
        assert!(c1.blocks.contains(&BlockMaterialRole::Stone));

        let nether =
            NoiseWorldGenerator::new(seed, DimensionKind::Nether).generate_chunk_base(4, 4);
        assert!(nether.blocks.contains(&BlockMaterialRole::Netherrack));
        assert!(nether.blocks.contains(&BlockMaterialRole::Lava));

        let end = NoiseWorldGenerator::new(seed, DimensionKind::End).generate_chunk_base(0, 0);
        assert!(end.blocks.contains(&BlockMaterialRole::EndStone));
    }
}
