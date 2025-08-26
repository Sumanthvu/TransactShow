use near_sdk::borsh::{self, BorshDeserialize, BorshSerialize};
use near_sdk::{
    env, near_bindgen, AccountId, PanicOnDefault, Promise, NearToken,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub type EventId = u64;
pub type TicketId = u64;
pub type Balance = u128;

#[derive(BorshDeserialize, BorshSerialize, Serialize, Deserialize, Clone)]
#[serde(crate = "near_sdk::serde")]
pub struct Event {
    pub organizer: AccountId,
    pub platform_fee: Balance,
    pub total_tickets: u32,
    pub event_date: u64,
    pub venue: String,
    pub description: String,
    pub event_image: String,
    pub base_ticket_price: Balance,
    pub tickets_sold: u32,
    pub stake_amount: Balance,
}

#[derive(BorshDeserialize, BorshSerialize, Serialize, Deserialize, Clone)]
#[serde(crate = "near_sdk::serde")]
pub struct TicketNft {
    pub event_id: EventId,
    pub ticket_number: u32,
    pub event_name: String,
    pub owner: AccountId,
}

#[derive(BorshDeserialize, BorshSerialize, PartialEq, Eq, Serialize, Deserialize, Clone, Copy)]
#[serde(crate = "near_sdk::serde")]
pub enum UserLevel {
    Bronze,
    Silver,
    Gold,
    Platinum,
}

impl UserLevel {
    pub fn from_ticket_count(tickets: u32) -> Self {
        match tickets {
            0..=2 => UserLevel::Bronze,
            3..=6 => UserLevel::Silver,
            7..=10 => UserLevel::Gold,
            _ => UserLevel::Platinum,
        }
    }
}

#[near_bindgen]
#[derive(BorshDeserialize, BorshSerialize)]
pub struct Contract {
    owner_id: AccountId,
    events: HashMap<EventId, Event>,
    event_ids_counter: EventId,
    event_tickets: HashMap<String, TicketNft>, // "event_id:ticket_number" => ticket
    user_tickets: HashMap<AccountId, Vec<String>>, // user => ticket keys owned
    user_total_tickets: HashMap<AccountId, u32>, // total tickets bought by user
    user_level: HashMap<AccountId, UserLevel>,
    user_level_nfts_minted: HashMap<AccountId, Vec<UserLevel>>,
    user_discount_nft: HashMap<AccountId, bool>, // indicates if special discount NFT unlocked
    organizer_stakes: HashMap<AccountId, Balance>, // organizer stakes
}

impl Default for Contract {
    fn default() -> Self {
        panic!("The contract should be initialized before usage")
    }
}

#[near_bindgen]
impl Contract {
    
    #[init]
    pub fn new(owner_id: AccountId) -> Self {
        Self {
            owner_id,
            events: HashMap::new(),
            event_ids_counter: 0,
            event_tickets: HashMap::new(),
            user_tickets: HashMap::new(),
            user_total_tickets: HashMap::new(),
            user_level: HashMap::new(),
            user_level_nfts_minted: HashMap::new(),
            user_discount_nft: HashMap::new(),
            organizer_stakes: HashMap::new(),
        }
    }

    #[payable]
    pub fn create_event(
        &mut self,
        platform_fee: Balance,
        total_tickets: u32,
        event_date: u64,
        venue: String,
        description: String,
        event_image: String,
        base_ticket_price: Balance,
    ) -> EventId {
        let organizer = env::signer_account_id();
        let attached_deposit = env::attached_deposit();

        assert!(
            attached_deposit.as_yoctonear() > 0,
            "You must stake some amount of NEAR to create an event"
        );

        self.event_ids_counter += 1;
        let event_id = self.event_ids_counter;

        let event = Event {
            organizer: organizer.clone(),
            platform_fee,
            total_tickets,
            event_date,
            venue,
            description,
            event_image,
            base_ticket_price,
            tickets_sold: 0,
            stake_amount: attached_deposit.as_yoctonear(),
        };

        self.events.insert(event_id, event);
        let prior_stake = self.organizer_stakes.get(&organizer).copied().unwrap_or(0);
        self.organizer_stakes
            .insert(organizer, prior_stake + attached_deposit.as_yoctonear());

        event_id
    }

    #[payable]
    pub fn buy_tickets(&mut self, event_id: EventId, quantity: u32) {
        let buyer = env::signer_account_id();
        let deposit = env::attached_deposit();

        let mut event = self
            .events
            .get(&event_id)
            .expect("Event does not exist")
            .clone();

        assert!(
            env::block_timestamp() < event.event_date,
            "Event has already passed"
        );

        let tickets_remaining = event.total_tickets - event.tickets_sold;
        assert!(tickets_remaining >= quantity, "Not enough tickets available");

        // Calculate total price with dynamic pricing and discounts
        let base_p = event.base_ticket_price as f64;
        let mut total_price: f64 = 0.0;

        let user_total_tickets = self.user_total_tickets.get(&buyer).copied().unwrap_or(0);
        let user_level = self.user_level.get(&buyer).copied().unwrap_or(UserLevel::Bronze);
        let mut discount_nft_available = self.user_discount_nft.get(&buyer).copied().unwrap_or(false);

        // Count how many tickets buyer already bought at this level to apply discount to first 2 tickets on level upgrade
        let user_tickets_at_level = self.get_user_tickets_at_current_level(buyer.clone(), user_level);

        for i in 0..quantity {
            // Ticket number for event increments
            let ticket_number = event.tickets_sold + i + 1;

            // Calculate ticket price: base + 0.1 * base per ticket index starting at zero
            let price_for_ticket = base_p * (1.0 + 0.1 * (ticket_number as f64 - 1.0));

            total_price += price_for_ticket;
        }

        // Now apply discounts per ticket in order: special offer + level upgrade discount
        // Discounts are per ticket, so recalculate with discounts applied
        // We will refund discount amounts from platform (not organizer):

        total_price = 0.0;

        for i in 0..quantity {
            let ticket_number = event.tickets_sold + i + 1;
            let mut ticket_price = base_p * (1.0 + 0.1 * (ticket_number as f64 - 1.0));

            // Check for special discount NFT (one ticket 70% price)
            let mut apply_special_discount = false;
            if discount_nft_available {
                apply_special_discount = true;
                discount_nft_available = false; // only 1 ticket discount
                self.user_discount_nft.insert(buyer.clone(), discount_nft_available);
            }

            // Level upgrade discount (first 2 tickets on level get 30% off)
            let mut apply_level_discount = false;
            if user_tickets_at_level < 2 && !apply_special_discount {
                apply_level_discount = true;
            }

            if apply_special_discount {
                ticket_price *= 0.7; // 30% off
            } else if apply_level_discount {
                ticket_price *= 0.7; // 30% off by platform
            }

            total_price += ticket_price;
        }

        // Check attached deposit covers total price after discounts
        assert!(
            deposit.as_yoctonear() as f64 >= total_price,
            "Attached deposit is less than ticket price (after discounts). Required: {}, Attached: {}",
            total_price,
            deposit.as_yoctonear()
        );

        // Transfer funds: 70% organizer, 30% platform
        let organizer_payment = NearToken::from_yoctonear((total_price * 0.7) as u128);
        let platform_payment = NearToken::from_yoctonear((total_price * 0.3) as u128);

        Promise::new(event.organizer.clone()).transfer(organizer_payment);
        Promise::new(self.owner_id.clone()).transfer(platform_payment);

        // Mint tickets NFTs
        for i in 0..quantity {
            let ticket_number = event.tickets_sold + i + 1;

            let ticket_nft = TicketNft {
                event_id,
                ticket_number,
                event_name: event.description.clone(),
                owner: buyer.clone(),
            };

            let ticket_key = format!("{}:{}", event_id, ticket_number);
            self.event_tickets.insert(ticket_key.clone(), ticket_nft);
            self.internal_add_user_ticket(buyer.clone(), ticket_key);
        }

        event.tickets_sold += quantity;
        self.events.insert(event_id, event);

        // Update user total tickets bought
        let new_user_total = user_total_tickets + quantity;
        self.user_total_tickets.insert(buyer.clone(), new_user_total);

        // Check and mint special discount NFT if unlocked (5 tickets total)
        if user_total_tickets < 5 && new_user_total >= 5 {
            // Mint discount NFT
            self.user_discount_nft.insert(buyer.clone(), true);
        }

        // Check user level upgrade
        let new_user_level = UserLevel::from_ticket_count(new_user_total);
        if new_user_level != user_level {
            self.user_level.insert(buyer.clone(), new_user_level);

            // Mint level NFT if not minted already for this level
            let mut minted_levels = self
                .user_level_nfts_minted
                .get(&buyer)
                .cloned()
                .unwrap_or_else(Vec::new);

            if !minted_levels.contains(&new_user_level) {
                minted_levels.push(new_user_level);
                self.user_level_nfts_minted.insert(buyer.clone(), minted_levels);
                // Mint level NFT call (not implemented fully here, just store presence)
                // Would typically emit an event or cross-contract call to NFT minting contract
            }
        }
    }

    pub fn claim_stake_refund(&mut self, event_id: EventId) {
        let caller = env::signer_account_id();
        let event = self.events.get(&event_id).expect("Event does not exist");
        assert_eq!(caller, event.organizer, "Only organizer can claim refund");
        assert!(
            env::block_timestamp() > event.event_date,
            "Event date has not passed yet"
        );

        let stake = self.organizer_stakes.get(&caller).copied().unwrap_or(0);
        assert!(stake > 0, "No stake to refund");

        // Refund 70% of stake
        let refund_amount = (stake * 70) / 100;

        // Remove or reduce organizer stake
        self.organizer_stakes.insert(caller.clone(), stake - refund_amount);

        Promise::new(caller).transfer(NearToken::from_yoctonear(refund_amount));
    }

    pub fn get_user_level(&self, account_id: AccountId) -> UserLevel {
        self.user_level.get(&account_id).copied().unwrap_or(UserLevel::Bronze)
    }

    pub fn get_user_tickets(&self, account_id: AccountId) -> Vec<TicketNft> {
        let tickets = self.user_tickets.get(&account_id);
        match tickets {
            Some(ticket_keys) => ticket_keys
                .iter()
                .filter_map(|ticket_key| {
                    self.event_tickets.get(ticket_key).cloned()
                })
                .collect(),
            None => vec![],
        }
    }

    pub fn get_event(&self, event_id: EventId) -> Option<Event> {
        self.events.get(&event_id).cloned()
    }

    pub fn get_all_events(&self) -> Vec<(EventId, Event)> {
        self.events.iter().map(|(k, v)| (*k, v.clone())).collect()
    }

    /// Internal helpers -----------------

    fn internal_add_user_ticket(&mut self, user: AccountId, ticket_key: String) {
        let mut tickets = self
            .user_tickets
            .get(&user)
            .cloned()
            .unwrap_or_else(Vec::new);
        tickets.push(ticket_key);
        self.user_tickets.insert(user, tickets);
    }

    fn get_user_tickets_at_current_level(&self, user: AccountId, level: UserLevel) -> u32 {
        let total_tickets = self.user_total_tickets.get(&user).copied().unwrap_or(0);

        // Calculate tickets at current level by subtracting tickets at lower levels
        // Bronze: 0-2, Silver: 3-6, Gold: 7-10, Platinum: 11+
        match level {
            UserLevel::Bronze => total_tickets.min(3),
            UserLevel::Silver => total_tickets.saturating_sub(3).min(4),
            UserLevel::Gold => total_tickets.saturating_sub(7).min(4),
            UserLevel::Platinum => total_tickets.saturating_sub(11),
        }
    }
}