//! Slice 2: 1:1 port of the five mixin classes in `mixin/`
//! (ClientPacketListener 348 lines, LocalPlayer 47, Minecraft 42,
//! MultiPlayerGameMode 60, Villager 23). The injected `extraVillagerData`
//! field lives on `seams::Villager` and the accessors port as
//! `interfaces::ExtraVillagerData`. Wrap-operation injection points become
//! plain functions of the same shape (original value in, wrapped value out).

use crate::auto_lectern::{AutoLectern, SIGNAL_ITEM, SIGNAL_PROF, SIGNAL_TRADE, SIGNAL_TRADE_OK};
use crate::commands_seam::{ClientCommandManager, CommandBuildContext, CommandDispatcher, FakeCommandSource, StringReader};
use crate::interfaces::ExtraVillagerData;
use crate::seams::{
    Component, ContainerInput, ChatFormatting, GameModeSeam, HashedStack, ItemStack, LevelSeam,
    MinecraftSeam, MerchantOffers, PlayerSeam, ServerboundGamePacket,
    Villager, VillagerProfessionHolder, enchantment_helper, util_get_millis, Item,
};
use crate::state::{ALAutoTrade, ALState};

// ----- VillagerMixin -----

/// Upstream `VillagerMixin` (23 lines): the accessors of the injected
/// `ExtraVillagerData` interface.
pub fn villager_set_prev_profession(vil: &mut Villager, profession: VillagerProfessionHolder) {
    ExtraVillagerData::autolec_set_prev_profession(vil, profession);
}

// ----- LocalPlayerMixin -----

/// Upstream `LocalPlayerMixin.onGetYRot(al, original)` (`sendPosition` yRot).
pub fn localplayer_send_position_y_rot(al: &AutoLectern, original: f32) -> f32 {
    if al.get_state() == ALState::Stopped {
        return original;
    }
    al.get_yaw()
}

/// Upstream `LocalPlayerMixin.onGetXRot(al, original)` (`sendPosition` xRot).
pub fn localplayer_send_position_x_rot(al: &AutoLectern, original: f32) -> f32 {
    if al.get_state() == ALState::Stopped {
        return original;
    }
    al.get_pitch()
}

/// Upstream `LocalPlayerMixin.onTickGetYRot(al, original)` (`sendChanges` yRot).
pub fn localplayer_send_changes_y_rot(al: &AutoLectern, original: f32) -> f32 {
    if al.get_state() == ALState::Stopped {
        return original;
    }
    al.get_yaw()
}

/// Upstream `LocalPlayerMixin.onTickGetXRot(al, original)` (`sendChanges` xRot).
pub fn localplayer_send_changes_x_rot(al: &AutoLectern, original: f32) -> f32 {
    if al.get_state() == ALState::Stopped {
        return original;
    }
    al.get_pitch()
}

// ----- MinecraftMixin -----

/// Upstream `MinecraftMixin.onClientTick(mc)`.
pub fn minecraft_on_client_tick(mc: &mut MinecraftSeam, al: &mut AutoLectern) {
    if al.get_state() != ALState::Stopped {
        mc.last_active_time = util_get_millis();
    }
    al.minecraft_tick_head(mc);
}

/// Upstream `MinecraftMixin.onStop(mc, al)` (runs before `Minecraft.stop()`).
pub fn minecraft_on_stop(mc: &MinecraftSeam, al: &AutoLectern) {
    if mc.running {
        let _ = AutoLectern::save_config(al);
    }
}

/// Upstream `MinecraftMixin.onTryStopDestroying(instance)` (wrap on
/// `stopDestroyBlock`).
pub fn minecraft_on_try_stop_destroying(al: &AutoLectern, instance: &mut GameModeSeam) {
    if al.get_state() != ALState::Stopped {
        return;
    }
    instance.stop_destroy_block();
}

// ----- MultiPlayerGameModeMixin -----

/// Upstream `MultiPlayerGameModeMixin.onUpdateBlockBreakingProgress(pos,
/// direction)`.
pub fn game_mode_on_update_block_breaking_progress(al: &AutoLectern, game_mode: &mut GameModeSeam) {
    if !al.break_cooldown
        && (al.get_state() == ALState::Breaking
            || (al.pre_breaking
                && (al.get_state() == ALState::WaitingProf || al.get_state() == ALState::WaitingTrade)))
    {
        game_mode.destroy_delay = 0;
    }
}

/// Upstream `MultiPlayerGameModeMixin.antiBlockBreaking(blockState, player,
/// blockView, blockPos)`. `original_progress` is the seam's
/// `getDestroyProgress` result.
pub fn game_mode_anti_block_breaking(al: &AutoLectern, game_mode: &GameModeSeam, original_progress: f32) -> f32 {
    if game_mode.destroy_progress + original_progress < 1.0 {
        return original_progress;
    }
    if al.pre_breaking && al.get_state() != ALState::Stopped && al.get_state() != ALState::Breaking {
        return 0.0;
    }
    original_progress
}

/// Upstream `MultiPlayerGameModeMixin.onUseItemGetXRot(instance, original)`.
pub fn game_mode_on_use_item_get_x_rot(al: &AutoLectern, original: f32) -> f32 {
    if al.get_state() == ALState::Stopped {
        return original;
    }
    al.get_pitch()
}

/// Upstream `MultiPlayerGameModeMixin.onUseItemGetYRot(instance, original)`.
pub fn game_mode_on_use_item_get_y_rot(al: &AutoLectern, original: f32) -> f32 {
    if al.get_state() == ALState::Stopped {
        return original;
    }
    al.get_yaw()
}

// ----- ClientPacketListenerMixin -----

/// Upstream `MenuType` (the port distinguishes the merchant menu only).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuTypeSeam {
    Merchant,
    Other,
}

/// The `@Unique` state the mixin keeps (`merchantSyncId`).
pub struct ClientPacketListenerState {
    pub merchant_sync_id: i32,
}

impl Default for ClientPacketListenerState {
    fn default() -> Self {
        ClientPacketListenerState { merchant_sync_id: -1 }
    }
}

/// Upstream static `findCheapestTrade(offers, plr)`.
fn find_cheapest_trade(offers: &MerchantOffers, plr: &PlayerSeam) -> i32 {
    let mut avail_emerald = 0;
    let mut avail_book = 0;
    let mut avail_paper = 0;
    for stack in &plr.inventory.items {
        if stack.is_empty {
            continue;
        }
        match stack.item {
            Item::Emerald => avail_emerald += stack.count,
            Item::Book => avail_book += stack.count,
            Item::Paper => avail_paper += stack.count,
            _ => {}
        }
    }
    let mut min_idx = -1;
    let mut min_cost = f32::MAX;
    let mut cur_idx = min_idx;
    for offer in offers {
        cur_idx += 1;
        let mut cur_cost = 0.0_f32;
        let first = &offer.cost_a;
        match first.item {
            Item::Emerald => {
                let count = first.count;
                if count > avail_emerald {
                    continue;
                }
                cur_cost += count as f32;
            }
            Item::Paper => {
                let count = first.count;
                if count > avail_paper {
                    continue;
                }
                cur_cost += count as f32 * 0.015625_f32;
            }
            Item::Book => {
                let count = first.count;
                if count > avail_book {
                    continue;
                }
                cur_cost += count as f32 * 0.146875_f32;
            }
            _ => continue,
        }
        if cur_cost < min_cost {
            min_idx = cur_idx;
            min_cost = cur_cost;
        }
    }
    min_idx
}

impl ClientPacketListenerState {
    /// Upstream `onInit` (registers the commands at connection setup with the
    /// world lookup; the level assert holds at join time).
    pub fn on_init(commands: &mut CommandDispatcher, registry_access: &CommandBuildContext, _al: &mut AutoLectern) {
        AutoLectern::register_commands(commands, registry_access);
    }

    /// Upstream `onOnCommandTree` (re-registers on the live registry access).
    pub fn on_command_tree(commands: &mut CommandDispatcher, registry_access: &CommandBuildContext, _al: &mut AutoLectern) {
        AutoLectern::register_commands(commands, registry_access);
    }

    /// Upstream `onOpenScreen(packet)`: returns true when the handler cancels
    /// (the mod captures the merchant menu id and swallows the screen).
    pub fn on_open_screen(&mut self, al: &AutoLectern, menu_type: MenuTypeSeam, container_id: i32) -> bool {
        if al.get_state() != ALState::WaitingTrade {
            return false;
        }
        if menu_type != MenuTypeSeam::Merchant {
            return false;
        }
        self.merchant_sync_id = container_id;
        true
    }

    /// Upstream `onCloseScreen(packet)`.
    pub fn on_close_screen(&mut self, container_id: i32) -> bool {
        if container_id != self.merchant_sync_id {
            return false;
        }
        self.merchant_sync_id = -1;
        true
    }

    /// Upstream `onPreEntityTrackerUpdate(packet, entity)`.
    pub fn on_pre_entity_tracker_update(vil: &mut Villager) {
        let prev = vil.profession.clone();
        ExtraVillagerData::autolec_set_prev_profession(vil, prev);
    }

    /// Upstream `onPostEntityTrackerUpdate(packet, entity)`.
    pub fn on_post_entity_tracker_update(al: &mut AutoLectern, vil: &Villager) {
        if al.get_state() != ALState::WaitingProf || al.get_updated_villager().is_some() {
            return;
        }
        // Upstream `entity instanceof Villager` (the port's caller passes a
        // villager, so the instance check holds by construction).
        let lec_pos = match al.get_lectern_pos() {
            Some(p) => p,
            None => return,
        };
        if lec_pos.dist_to_center_sqr(&vil.position) > 8.0 {
            return;
        }
        if !vil.profession.is(VillagerProfessionHolder::LIBRARIAN) {
            return;
        }
        let prev_is_librarian = vil
            .autolec_prev_profession
            .as_ref()
            .map(|p| p.is(VillagerProfessionHolder::LIBRARIAN))
            .unwrap_or(false);
        if prev_is_librarian {
            return;
        }
        al.set_updated_villager(Some(vil.clone()));
        al.signal(SIGNAL_PROF);
    }

    /// Upstream `onItemPickupAnimation(packet, ...)`.
    pub fn on_item_pickup_animation(al: &mut AutoLectern, item_entity_item: &ItemStack) {
        if al.get_state() != ALState::WaitingItem {
            return;
        }
        if item_entity_item.item == Item::Lectern {
            al.signal(SIGNAL_ITEM);
        }
    }

    /// Upstream `checkTrades(AL, offers, plr)`.
    fn check_trades(
        &self,
        al: &mut AutoLectern,
        offers: &MerchantOffers,
        plr: &mut PlayerSeam,
        world: &LevelSeam,
    ) -> i32 {
        for (cur_idx, offer) in offers.iter().enumerate() {
            let sell_item = &offer.result;
            if sell_item.item != Item::EnchantedBook {
                continue;
            }
            if !enchantment_helper::can_store_enchantments(sell_item) {
                continue;
            }
            let enchantments = enchantment_helper::get_enchantments_for_crafting(sell_item);
            if enchantments.is_empty() {
                continue;
            }
            for entry in &enchantments {
                if al.log_trade {
                    plr.send_system_message(
                        Component::literal("[Auto Lectern] ")
                            .with_style(ChatFormatting::Yellow)
                            .append(
                                Component::literal(offer.base_cost_a.count.to_string())
                                    .with_style(ChatFormatting::Green)
                                    .append(
                                        Component::literal(" emeralds for ")
                                            .with_style(ChatFormatting::White)
                                            .append(Component::literal(
                                                enchantment_helper::get_fullname(&entry.enchant, entry.level),
                                            ))
                                            .append(
                                                Component::literal(format!(" [{}]", al.attempts))
                                                    .with_style(ChatFormatting::White),
                                            ),
                                    ),
                            ),
                    );
                }
                let goal_met = al.get_goal_met(world, offer.base_cost_a.count, &entry.identifier, entry.level);
                if goal_met != -1 {
                    al.set_last_goal_met(goal_met as usize);
                    return cur_idx as i32;
                }
            }
        }
        -1
    }

    /// Upstream `attemptLockTrade(AL, offers, plr, tarIdx)`.
    fn attempt_lock_trade(&self, al: &AutoLectern, offers: &MerchantOffers, plr: &mut PlayerSeam, tar_idx: i32) {
        let empty_slot = plr.inventory.get_free_slot();
        if empty_slot == -1 {
            return;
        }
        if al.auto_trade == ALAutoTrade::Enchant {
            let mut avail_emerald = 0;
            let mut avail_book = 0;
            for stack in &plr.inventory.items {
                if stack.is_empty {
                    continue;
                }
                match stack.item {
                    Item::Emerald => avail_emerald += stack.count,
                    Item::Book => avail_book += stack.count,
                    _ => {}
                }
            }
            let tar_offer = &offers[tar_idx as usize];
            let first = &tar_offer.cost_a;
            if first.item != Item::Emerald {
                return;
            }
            let second = &tar_offer.cost_b;
            if second.item != Item::Book {
                return;
            }
            if first.count > avail_emerald || second.count > avail_book {
                return;
            }
            plr.send_game(ServerboundGamePacket::SelectTrade { item: tar_idx });
            plr.send_game(ServerboundGamePacket::ContainerClick {
                container_id: self.merchant_sync_id,
                state_id: 6,
                slot: 2,
                mouse_button: 0,
                click_type: ContainerInput::Pickup,
                hashed_stack: HashedStack::create(&tar_offer.result),
            });
            plr.send_game(ServerboundGamePacket::ContainerClick {
                container_id: self.merchant_sync_id,
                state_id: 6,
                slot: empty_slot,
                mouse_button: 0,
                click_type: ContainerInput::Pickup,
                hashed_stack: HashedStack::create(&crate::seams::EMPTY),
            });
        } else {
            let min_idx = find_cheapest_trade(offers, plr);
            if min_idx == -1 {
                return;
            }
            let min_offer = &offers[min_idx as usize];
            plr.send_game(ServerboundGamePacket::SelectTrade { item: min_idx });
            plr.send_game(ServerboundGamePacket::ContainerClick {
                container_id: self.merchant_sync_id,
                state_id: 6,
                slot: 2,
                mouse_button: 0,
                click_type: ContainerInput::Pickup,
                hashed_stack: HashedStack::create(&min_offer.result),
            });
            plr.send_game(ServerboundGamePacket::ContainerClick {
                container_id: self.merchant_sync_id,
                state_id: 6,
                slot: empty_slot,
                mouse_button: 0,
                click_type: ContainerInput::Pickup,
                hashed_stack: HashedStack::create(&crate::seams::EMPTY),
            });
        }
    }

    /// Upstream `determineTrades(offers)`.
    fn determine_trades(
        &mut self,
        al: &mut AutoLectern,
        offers: &MerchantOffers,
        plr: Option<&mut PlayerSeam>,
        world: &LevelSeam,
    ) {
        let Some(plr) = plr else { return };
        if al.get_state() != ALState::WaitingTrade {
            return;
        }
        al.attempts += 1;
        let tar_idx = self.check_trades(al, offers, plr, world);
        if tar_idx == -1 {
            al.signal(SIGNAL_TRADE);
            return;
        }
        al.signal(SIGNAL_TRADE | SIGNAL_TRADE_OK);
        if al.auto_trade != ALAutoTrade::Off {
            self.attempt_lock_trade(al, offers, plr, tar_idx);
        }
    }

    /// Upstream `onSetTradeOffers(packet)`: returns true when the handler
    /// cancels (the mod reads the offers, trades, and closes the menu itself).
    pub fn on_set_trade_offers(
        &mut self,
        al: &mut AutoLectern,
        container_id: i32,
        offers: &MerchantOffers,
        mc: &mut MinecraftSeam,
        world: &LevelSeam,
    ) -> bool {
        if container_id != self.merchant_sync_id {
            return false;
        }
        let mut plr = mc.player.take();
        self.determine_trades(al, offers, plr.as_mut(), world);
        mc.player = plr;
        if let Some(p) = mc.player.as_mut() {
            p.send_game(ServerboundGamePacket::ContainerClose { container_id: self.merchant_sync_id });
        }
        true
    }
}

/// Upstream `onSendChatCommand(message)`: returns true when the handler
/// cancels (the client-side command ran instead of being sent).
pub fn on_send_chat_command(
    commands: &CommandDispatcher,
    source: &mut FakeCommandSource,
    al: &mut AutoLectern,
    message: &str,
) -> bool {
    // Upstream `sendCommand(String)` is called with the command already
    // stripped of its leading slash (the packet field carries it bare); the
    // seam accepts the chat form and strips one '/' to match that contract.
    let command = message.strip_prefix('/').unwrap_or(message);
    let mut reader = StringReader::new(command);
    let command_name = if reader.can_read() { reader.read_unquoted_string() } else { String::new() };
    reader.set_cursor(0);
    if ClientCommandManager::is_client_side_command(&command_name) {
        ClientCommandManager::execute_command(source, &mut reader, message, al, commands);
        return true;
    }
    false
}

/// Upstream `sendCommand(command, afterActionScreen)` (the unattended route).
pub fn send_unattended_command(
    commands: &CommandDispatcher,
    source: &mut FakeCommandSource,
    al: &mut AutoLectern,
    command: &str,
) -> bool {
    on_send_chat_command(commands, source, al, command)
}

/// Upstream `onSetValuesFromPositionPacketYRot(instance, original)`.
pub fn client_on_set_values_from_position_packet_y_rot(al: &AutoLectern, original: f32) -> f32 {
    if al.get_state() == ALState::Stopped {
        return original;
    }
    al.get_yaw()
}

/// Upstream `onSetValuesFromPositionPacketXRot(instance, original)`.
pub fn client_on_set_values_from_position_packet_x_rot(al: &AutoLectern, original: f32) -> f32 {
    if al.get_state() == ALState::Stopped {
        return original;
    }
    al.get_pitch()
}

/// Upstream `onMovePlayerGetXRot(instance, original)`.
pub fn client_on_move_player_get_x_rot(al: &AutoLectern, original: f32) -> f32 {
    if al.get_state() == ALState::Stopped {
        return original;
    }
    al.get_pitch()
}

/// Upstream `onMovePlayerGetYRot(instance, original)`.
pub fn client_on_move_player_get_y_rot(al: &AutoLectern, original: f32) -> f32 {
    if al.get_state() == ALState::Stopped {
        return original;
    }
    al.get_yaw()
}

/// Test-visible alias for the static `findCheapestTrade`.
pub fn find_cheapest_trade_public(offers: &MerchantOffers, plr: &PlayerSeam) -> i32 {
    find_cheapest_trade(offers, plr)
}
