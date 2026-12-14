//! A player's pack: a fixed number of slots, each empty or holding a stack.

use serde::{Deserialize, Serialize};

use crate::data::{GameData, ItemId};

pub const INVENTORY_SLOTS: usize = 24;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemStack {
    pub item: ItemId,
    pub qty: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inventory {
    pub slots: Vec<Option<ItemStack>>,
}

impl Default for Inventory {
    fn default() -> Self {
        Self {
            slots: vec![None; INVENTORY_SLOTS],
        }
    }
}

impl Inventory {
    /// Whether `qty` of `item` would fit.
    pub fn has_room_for(&self, data: &GameData, item: &str, qty: u32) -> bool {
        self.clone().add(data, item, qty) == 0
    }

    /// Adds as much as fits and returns how many didn't. Stackable items
    /// join an existing stack, or take one free slot; others take one slot each.
    pub fn add(&mut self, data: &GameData, item: &str, qty: u32) -> u32 {
        let stackable = data.item(item).is_some_and(|d| d.stackable);
        if qty == 0 {
            return 0;
        }
        if stackable {
            if let Some(stack) = self.slots.iter_mut().flatten().find(|s| s.item == item) {
                let room = u32::MAX - stack.qty;
                let added = qty.min(room);
                stack.qty += added;
                return qty - added;
            }
            return match self.slots.iter_mut().find(|s| s.is_none()) {
                Some(slot) => {
                    *slot = Some(ItemStack {
                        item: item.to_string(),
                        qty,
                    });
                    0
                }
                None => qty,
            };
        }
        let mut left = qty;
        for slot in self.slots.iter_mut().filter(|s| s.is_none()) {
            if left == 0 {
                break;
            }
            *slot = Some(ItemStack {
                item: item.to_string(),
                qty: 1,
            });
            left -= 1;
        }
        left
    }

    /// Empties a slot and returns what was in it.
    pub fn take(&mut self, slot: usize) -> Option<ItemStack> {
        self.slots.get_mut(slot).and_then(Option::take)
    }

    /// Swaps two slots. Out-of-range indexes do nothing.
    pub fn swap(&mut self, a: usize, b: usize) {
        if a < self.slots.len() && b < self.slots.len() {
            self.slots.swap(a, b);
        }
    }

    pub fn count(&self, item: &str) -> u32 {
        self.slots
            .iter()
            .flatten()
            .filter(|s| s.item == item)
            .map(|s| s.qty)
            .sum()
    }

    pub fn items(&self) -> impl Iterator<Item = &ItemStack> {
        self.slots.iter().flatten()
    }

    pub fn free_slots(&self) -> usize {
        self.slots.iter().filter(|s| s.is_none()).count()
    }

    /// Removes `qty` of `item` across however many slots hold it, or nothing
    /// at all if there aren't that many. Returns whether it did.
    pub fn remove(&mut self, item: &str, qty: u32) -> bool {
        if self.count(item) < qty {
            return false;
        }
        let mut left = qty;
        for slot in self.slots.iter_mut().rev() {
            if left == 0 {
                break;
            }
            if let Some(stack) = slot
                && stack.item == item
            {
                let taken = stack.qty.min(left);
                stack.qty -= taken;
                left -= taken;
                if stack.qty == 0 {
                    *slot = None;
                }
            }
        }
        true
    }
}

pub const VAULT_SLOTS: usize = 200;

/// The Cinderhold vault: many more slots than a pack, and every item stacks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Vault {
    pub slots: Vec<Option<ItemStack>>,
}

impl Default for Vault {
    fn default() -> Self {
        Self {
            slots: vec![None; VAULT_SLOTS],
        }
    }
}

impl Vault {
    /// Adds to the item's stack, or a free slot. Returns false if the vault is full.
    pub fn deposit(&mut self, item: &str, qty: u32) -> bool {
        if qty == 0 {
            return true;
        }
        if let Some(stack) = self.slots.iter_mut().flatten().find(|s| s.item == item) {
            stack.qty = stack.qty.saturating_add(qty);
            return true;
        }
        match self.slots.iter_mut().find(|s| s.is_none()) {
            Some(slot) => {
                *slot = Some(ItemStack {
                    item: item.to_string(),
                    qty,
                });
                true
            }
            None => false,
        }
    }

    /// Takes up to `qty` from a slot; returns what was taken.
    pub fn withdraw(&mut self, slot: usize, qty: u32) -> Option<ItemStack> {
        let stack = self.slots.get_mut(slot)?.as_mut()?;
        let taken = stack.qty.min(qty);
        if taken == 0 {
            return None;
        }
        stack.qty -= taken;
        let item = stack.item.clone();
        if stack.qty == 0 {
            self.slots[slot] = None;
        }
        Some(ItemStack { item, qty: taken })
    }

    pub fn count(&self, item: &str) -> u32 {
        self.slots
            .iter()
            .flatten()
            .filter(|s| s.item == item)
            .map(|s| s.qty)
            .sum()
    }
}

/// How many of `item` the inventory can take right now.
pub fn room_for(inv: &Inventory, data: &GameData, item: &str) -> u32 {
    let stackable = data.item(item).is_some_and(|d| d.stackable);
    if stackable {
        if inv.count(item) > 0 || inv.free_slots() > 0 {
            u32::MAX - inv.count(item)
        } else {
            0
        }
    } else {
        inv.free_slots() as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> GameData {
        let files = crate::data::test_files(
            r#"(id: "logs", name: "Logs", examine: "x"), (id: "grubs", name: "Grubs", examine: "x", stackable: true),"#,
        );
        GameData::parse(std::array::from_fn(|i| files[i].as_str())).unwrap()
    }

    #[test]
    fn unstackable_items_take_a_slot_each() {
        let d = data();
        let mut inv = Inventory::default();
        assert_eq!(inv.add(&d, "logs", 3), 0);
        assert_eq!(inv.count("logs"), 3);
        assert_eq!(inv.free_slots(), INVENTORY_SLOTS - 3);
    }

    #[test]
    fn stackable_items_share_a_slot() {
        let d = data();
        let mut inv = Inventory::default();
        inv.add(&d, "grubs", 10);
        inv.add(&d, "grubs", 5);
        assert_eq!(inv.count("grubs"), 15);
        assert_eq!(inv.free_slots(), INVENTORY_SLOTS - 1);
    }

    #[test]
    fn full_pack_returns_leftovers() {
        let d = data();
        let mut inv = Inventory::default();
        assert_eq!(inv.add(&d, "logs", 30), 30 - INVENTORY_SLOTS as u32);
        assert!(!inv.has_room_for(&d, "logs", 1));
        assert!(
            !inv.has_room_for(&d, "grubs", 1),
            "no free slot for a new stack"
        );
        inv.take(4);
        assert!(inv.has_room_for(&d, "logs", 1));
        assert_eq!(inv.count("logs"), INVENTORY_SLOTS as u32 - 1);
    }

    #[test]
    fn remove_is_all_or_nothing() {
        let d = data();
        let mut inv = Inventory::default();
        inv.add(&d, "logs", 3);
        inv.add(&d, "grubs", 10);
        assert!(!inv.remove("logs", 4));
        assert_eq!(inv.count("logs"), 3, "untouched");
        assert!(inv.remove("logs", 2));
        assert_eq!(inv.count("logs"), 1);
        assert!(inv.remove("grubs", 10));
        assert_eq!(inv.count("grubs"), 0);
        assert_eq!(
            inv.free_slots(),
            INVENTORY_SLOTS - 1,
            "emptied stacks free their slot"
        );
    }

    #[test]
    fn room() {
        let d = data();
        let mut inv = Inventory::default();
        assert_eq!(room_for(&inv, &d, "logs"), INVENTORY_SLOTS as u32);
        inv.add(&d, "grubs", 1);
        inv.add(&d, "logs", 23);
        assert_eq!(room_for(&inv, &d, "logs"), 0);
        assert!(
            room_for(&inv, &d, "grubs") > 1_000,
            "joins the existing stack"
        );
    }

    #[test]
    fn vault_stacks_everything() {
        let mut v = Vault::default();
        assert!(v.deposit("logs", 3));
        assert!(v.deposit("logs", 2));
        assert_eq!(v.count("logs"), 5);
        assert_eq!(v.slots.iter().flatten().count(), 1);
        assert_eq!(v.withdraw(0, 2).unwrap().qty, 2);
        assert_eq!(v.withdraw(0, 99).unwrap().qty, 3, "only what's there");
        assert_eq!(v.withdraw(0, 1), None);
        for i in 0..VAULT_SLOTS {
            assert!(v.deposit(&format!("item{i}"), 1));
        }
        assert!(!v.deposit("one_too_many", 1));
        assert!(
            v.deposit("item5", 1),
            "existing stacks still grow when full"
        );
    }

    #[test]
    fn take_and_swap() {
        let d = data();
        let mut inv = Inventory::default();
        inv.add(&d, "logs", 1);
        inv.swap(0, 5);
        assert!(inv.slots[0].is_none());
        assert_eq!(inv.take(5).unwrap().item, "logs");
        assert_eq!(inv.take(5), None);
        assert_eq!(inv.take(999), None);
        inv.swap(0, 999);
    }
}
