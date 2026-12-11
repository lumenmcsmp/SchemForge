use schemforge::export::{litematic, schem};
use schemforge::nbt::{self, Tag};
use schemforge::plan::Plan;
use schemforge::world::{Limits, World};

fn cottage() -> schemforge::world::Grid {
    let plan = Plan::from_text(include_str!("../examples/cottage.json")).unwrap();
    World::compile(&plan, Limits::default()).into_grid().unwrap()
}

#[test]
fn schem_roundtrips() {
    let g = cottage();
    let bytes = schem::encode(&g, "t", 4189).unwrap();
    let (data, pal) = schem::decode_blocks(&bytes).unwrap();
    assert_eq!(data, g.data);
    assert_eq!(pal, g.palette.len());
}

#[test]
fn litematic_roundtrips() {
    let g = cottage();
    let bytes = litematic::encode(&g, "t", "d", 4189).unwrap();
    let (_, root) = nbt::from_bytes(&nbt::gunzip(&bytes).unwrap()).unwrap();
    let Tag::Compound(regions) = root.get("Regions").unwrap() else { panic!() };
    let region = &regions[0].1;
    let Some(Tag::LongArray(longs)) = region.get("BlockStates") else { panic!() };
    let Some(Tag::List(pal)) = region.get("BlockStatePalette") else { panic!() };
    let bits = litematic::bits_for(pal.len());
    assert_eq!(litematic::unpack(longs, bits, g.volume()), g.data);
    assert_eq!(pal.len(), g.palette.len());
}
