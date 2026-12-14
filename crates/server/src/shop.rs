//! Shops: shared stock that sells out and restocks, and buying and selling
//! for embers. Pure functions, like [`crate::gather`].

use emberreach_shared::data::{COINS, GameData, ItemId, ShopDef};
use emberreach_shared::inventory::{Inventory, room_for};

#[derive(Debug, Clone)]
pub struct ShopState {
    pub def: ShopDef,
    /// What's on the shelves now: the shop's own goods first, then
    /// anything players have sold it.
    pub stock: Vec<(ItemId, u32)>,
}

impl ShopState {
    pub fn new(def: &ShopDef) -> Self {
        Self {
            stock: def.stock.clone(),
            def: def.clone(),
        }
    }

    pub fn stock_of(&self, item: &str) -> u32 {
        self.stock
            .iter()
            .find(|(i, _)| i == item)
            .map_or(0, |(_, n)| *n)
    }

    fn normal_stock(&self, item: &str) -> u32 {
        self.def
            .stock
            .iter()
            .find(|(i, _)| i == item)
            .map_or(0, |(_, n)| *n)
    }

    fn adjust(&mut self, item: &str, delta: i64) {
        match self.stock.iter_mut().find(|(i, _)| i == item) {
            Some((_, n)) => *n = (*n as i64 + delta).max(0) as u32,
            None if delta > 0 => self.stock.push((item.to_string(), delta as u32)),
            None => {}
        }
    }

    /// Moves every item one step towards its normal stock. Returns whether
    /// anything changed.
    pub fn restock(&mut self) -> bool {
        let mut changed = false;
        let normals: Vec<u32> = self
            .stock
            .iter()
            .map(|(i, _)| self.normal_stock(i))
            .collect();
        for ((_, n), normal) in self.stock.iter_mut().zip(normals) {
            if *n < normal {
                *n += 1;
                changed = true;
            } else if *n > normal {
                *n -= 1;
                changed = true;
            }
        }
        // Sold-in goods that have all drifted away leave the shelves.
        let def = &self.def;
        self.stock
            .retain(|(i, n)| *n > 0 || def.stock.iter().any(|(own, _)| own == i));
        changed
    }
}

/// Buys up to `qty`, limited by stock, embers and room. Returns the line to
/// show the player, or why nothing was bought.
pub fn buy(
    data: &GameData,
    shop: &mut ShopState,
    inv: &mut Inventory,
    item: &str,
    qty: u32,
) -> Result<String, String> {
    let def = data
        .item(item)
        .filter(|_| shop.stock.iter().any(|(i, _)| i == item));
    let Some(def) = def else {
        return Err(format!("{} doesn't sell that.", shop.def.keeper));
    };
    let name = def.name.to_lowercase();
    let price = def.value.max(1);
    let available = shop.stock_of(item);
    if available == 0 {
        return Err(format!("The {name} is sold out. Check back soon."));
    }
    let coins = inv.count(COINS);
    if coins < price {
        return Err(format!(
            "You can't afford that: {name} costs {price} embers."
        ));
    }
    let n = qty
        .min(available)
        .min(coins / price)
        .min(room_for(inv, data, item));
    if n == 0 {
        return Err("Your pack is full.".to_string());
    }
    let paid = price * n;
    inv.remove(COINS, paid);
    let left = inv.add(data, item, n);
    debug_assert_eq!(left, 0, "room was checked");
    shop.adjust(item, -(n as i64));
    Ok(if n == 1 {
        format!("You buy the {name} for {paid} embers.")
    } else {
        format!("You buy {name} ×{n} for {paid} embers.")
    })
}

/// Sells up to `qty` of the item in `slot`. Returns the line to show the
/// player, or why nothing was sold.
pub fn sell(
    data: &GameData,
    shop: &mut ShopState,
    inv: &mut Inventory,
    slot: usize,
    qty: u32,
) -> Result<String, String> {
    let Some(item) = inv
        .slots
        .get(slot)
        .and_then(|s| s.as_ref())
        .map(|s| s.item.clone())
    else {
        return Err("There's nothing there to sell.".to_string());
    };
    let def = data.item(&item).expect("inventory items exist in the data");
    let name = def.name.to_lowercase();
    if !shop.def.will_buy(def) || def.sell_price() == 0 {
        return Err(format!(
            "{} isn't interested in the {name}.",
            shop.def.keeper
        ));
    }
    let n = qty.min(inv.count(&item));
    if n == 0 {
        return Err("There's nothing there to sell.".to_string());
    }
    let earned = def.sell_price() * n;
    let before = inv.clone();
    inv.remove(&item, n);
    if inv.add(data, COINS, earned) > 0 {
        *inv = before;
        return Err("You've no room for the embers.".to_string());
    }
    shop.adjust(&item, n as i64);
    Ok(if n == 1 {
        format!("You sell the {name} for {earned} embers.")
    } else {
        format!("You sell {name} ×{n} for {earned} embers.")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use emberreach_shared::inventory::INVENTORY_SLOTS;

    fn provisions(data: &GameData) -> ShopState {
        ShopState::new(data.shop("provisions").unwrap())
    }

    fn with_coins(data: &GameData, coins: u32) -> Inventory {
        let mut inv = Inventory::default();
        inv.add(data, COINS, coins);
        inv
    }

    #[test]
    fn buying() {
        let data = GameData::builtin();
        let mut shop = provisions(&data);
        let mut inv = with_coins(&data, 10);
        let vials = shop.stock_of("vial");
        assert_eq!(
            buy(&data, &mut shop, &mut inv, "vial", 2).unwrap(),
            "You buy empty vial ×2 for 6 embers."
        );
        assert_eq!(inv.count("vial"), 2);
        assert_eq!(inv.count(COINS), 4);
        assert_eq!(shop.stock_of("vial"), vials - 2);
        // Only as many as you can afford.
        buy(&data, &mut shop, &mut inv, "vial", 50).unwrap();
        assert_eq!(inv.count("vial"), 3);
        assert_eq!(inv.count(COINS), 1);
        assert!(
            buy(&data, &mut shop, &mut inv, "vial", 1)
                .unwrap_err()
                .contains("can't afford")
        );
        assert!(
            buy(&data, &mut shop, &mut inv, "glass_pick", 1)
                .unwrap_err()
                .contains("doesn't sell")
        );
    }

    #[test]
    fn selling_out_and_restocking() {
        let data = GameData::builtin();
        let mut shop = provisions(&data);
        let mut inv = with_coins(&data, 10_000);
        let normal = shop.stock_of("flint_pick");
        buy(&data, &mut shop, &mut inv, "flint_pick", 99).unwrap();
        assert_eq!(shop.stock_of("flint_pick"), 0);
        assert!(
            buy(&data, &mut shop, &mut inv, "flint_pick", 1)
                .unwrap_err()
                .contains("sold out")
        );
        for _ in 0..normal {
            assert!(shop.restock());
        }
        assert_eq!(shop.stock_of("flint_pick"), normal);
        while shop.restock() {}
        assert_eq!(shop.stock_of("flint_pick"), normal, "stops at normal");
    }

    #[test]
    fn selling_and_drifting_away() {
        let data = GameData::builtin();
        let mut shop = provisions(&data);
        let mut inv = Inventory::default();
        inv.add(&data, "cinder_bar", 3);
        let slot = inv.slots.iter().position(|s| s.is_some()).unwrap();
        let each = data.item("cinder_bar").unwrap().sell_price();
        assert_eq!(
            sell(&data, &mut shop, &mut inv, slot, 3).unwrap(),
            format!("You sell cinder bar ×3 for {} embers.", each * 3)
        );
        assert_eq!(inv.count(COINS), each * 3);
        assert_eq!(inv.count("cinder_bar"), 0);
        assert_eq!(
            shop.stock_of("cinder_bar"),
            3,
            "now on the shelf for others"
        );
        for _ in 0..3 {
            shop.restock();
        }
        assert_eq!(shop.stock_of("cinder_bar"), 0);
        assert!(
            !shop.stock.iter().any(|(i, _)| i == "cinder_bar"),
            "gone from the shelves"
        );
    }

    #[test]
    fn picky_shops_and_worthless_things() {
        let data = GameData::builtin();
        let mut smithy = ShopState::new(data.shop("smithy").unwrap());
        let mut inv = Inventory::default();
        inv.add(&data, "raw_ashfin", 1);
        inv.add(&data, "burnt_fish", 1);
        assert!(
            sell(&data, &mut smithy, &mut inv, 0, 1)
                .unwrap_err()
                .contains("isn't interested")
        );
        let mut general = provisions(&data);
        assert!(
            sell(&data, &mut general, &mut inv, 1, 1)
                .unwrap_err()
                .contains("isn't interested")
        );
        assert!(
            sell(&data, &mut general, &mut inv, 9, 1)
                .unwrap_err()
                .contains("nothing there")
        );
    }

    #[test]
    fn full_pack() {
        let data = GameData::builtin();
        let mut shop = provisions(&data);
        let mut inv = with_coins(&data, 100);
        inv.add(&data, "ashwood_logs", INVENTORY_SLOTS as u32 - 1);
        assert_eq!(
            buy(&data, &mut shop, &mut inv, "vial", 1).unwrap_err(),
            "Your pack is full."
        );
        assert_eq!(inv.count(COINS), 100, "nothing charged");
    }
}
