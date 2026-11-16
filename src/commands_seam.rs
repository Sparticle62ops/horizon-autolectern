//! Slice 2: 1:1 port of `commands/AutoLec.java` (428 lines),
//! `commands/ClientCommandManager.java` and `commands/FakeCommandSource.java`.
//!
//! Brigadier itself is an engine surface: the dispatcher, builders, argument
//! types and `StringReader` land behind a minimal seam with the same tree
//! shape, and the chat side (`addClientSystemMessage`, `sendSystemMessage`,
//! `resetChatScroll`) rides the existing chat/player seams.

use crate::auto_lectern::AutoLectern;
use crate::goal::Identifier;
use crate::seams::{ChatFormatting, ClickEvent, Component, Enchantment, EnchantmentRegistry, MinecraftSeam};
use crate::state::ALAutoTrade;
use crate::state::ALState;

// ----- StringReader seam (upstream `com.mojang.brigadier.StringReader`) -----

pub struct StringReader {
    pub input: String,
    pub cursor: usize,
}

impl StringReader {
    pub fn new(input: &str) -> StringReader {
        StringReader { input: input.to_string(), cursor: 0 }
    }
    pub fn can_read(&self) -> bool {
        self.cursor < self.input.len()
    }
    pub fn set_cursor(&mut self, cursor: usize) {
        self.cursor = cursor;
    }
    /// Upstream `readUnquotedString()`.
    pub fn read_unquoted_string(&mut self) -> String {
        let start = self.cursor;
        while self.can_read() {
            let c = self.input.as_bytes()[self.cursor] as char;
            if c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-' || c == '+' || c == ':' {
                self.cursor += 1;
            } else {
                break;
            }
        }
        self.input[start..self.cursor].to_string()
    }
    /// Upstream `skipWhitespace()`.
    pub fn skip_whitespace(&mut self) {
        while self.can_read() && self.input.as_bytes()[self.cursor] == b' ' {
            self.cursor += 1;
        }
    }
}

// ----- CommandSyntaxException seam -----

/// Upstream `CommandSyntaxException` surface the mod's catch block reads
/// (`getRawMessage`, `getInput`, `getCursor`).
pub struct CommandSyntaxException {
    pub raw_message: String,
    pub input: Option<String>,
    pub cursor: i32,
}

impl CommandSyntaxException {
    fn new(raw_message: impl Into<String>) -> CommandSyntaxException {
        CommandSyntaxException { raw_message: raw_message.into(), input: None, cursor: 0 }
    }
}

// ----- Argument types, context, builder seam -----

/// Upstream `IntegerArgumentType.integer(min, max)` and
/// `ResourceArgument.resource(registryAccess, Registries.ENCHANTMENT)`.
#[derive(Clone, Debug)]
pub enum ArgumentType {
    Integer { min: i32, max: i32 },
    EnchantmentResource,
}

/// Upstream `Holder.Reference<Enchantment>` resolved from the registry.
#[derive(Clone, Debug)]
pub struct EnchantmentHolder {
    pub identifier: Identifier,
    pub value: Enchantment,
}

#[derive(Clone, Debug)]
pub enum ArgValue {
    Int(i32),
    Enchantment(EnchantmentHolder),
}

/// Upstream `CommandContext<ClientSuggestionProvider>`.
pub struct CommandContext {
    pub args: std::collections::BTreeMap<String, ArgValue>,
}

impl CommandContext {
    fn new() -> CommandContext {
        CommandContext { args: std::collections::BTreeMap::new() }
    }
    /// Upstream `IntegerArgumentType.getInteger(ctx, name)`.
    pub fn get_integer(&self, name: &str) -> i32 {
        match self.args.get(name) {
            Some(ArgValue::Int(v)) => *v,
            _ => 0,
        }
    }
    /// Upstream `AutoLec.getEnchantment(ctx)` (the cast plus the
    /// `registryKey.isFor(Registries.ENCHANTMENT)` check; our parser only
    /// produces enchantment holders, so it resolves or is absent).
    pub fn get_enchantment(&self, name: &str) -> Option<EnchantmentHolder> {
        match self.args.get(name) {
            Some(ArgValue::Enchantment(h)) => Some(h.clone()),
            _ => None,
        }
    }
}

/// Upstream `CommandExec = ctx -> int`.
pub type CommandExec = Box<dyn Fn(&mut AutoLectern, &mut FakeCommandSource, &CommandContext) -> i32>;

/// Upstream builder kinds: `LiteralArgumentBuilder.literal` /
/// `RequiredArgumentBuilder.argument`.
#[derive(Clone, Debug)]
pub enum CommandNodeKind {
    Literal,
    Argument(ArgumentType),
}

/// Upstream `ArgumentBuilder` node (`then` children plus `executes`).
pub struct CommandNode {
    pub name: String,
    pub kind: CommandNodeKind,
    pub children: Vec<CommandNode>,
    pub executes: Option<CommandExec>,
}

/// Upstream `LiteralArgumentBuilder.literal(name)`.
pub fn literal(name: &str) -> CommandNode {
    CommandNode { name: name.to_string(), kind: CommandNodeKind::Literal, children: Vec::new(), executes: None }
}

/// Upstream `RequiredArgumentBuilder.argument(name, type)`.
pub fn argument(name: &str, kind: ArgumentType) -> CommandNode {
    CommandNode { name: name.to_string(), kind: CommandNodeKind::Argument(kind), children: Vec::new(), executes: None }
}

impl CommandNode {
    /// Upstream `.then(builder)`.
    pub fn then(mut self, child: CommandNode) -> CommandNode {
        self.children.push(child);
        self
    }
    /// Upstream `.executes(lambda)`.
    pub fn executes(mut self, f: CommandExec) -> CommandNode {
        self.executes = Some(f);
        self
    }
}

/// Upstream `CommandBuildContext` (the world lookup the resource argument
/// resolves enchantments against).
#[derive(Default)]
pub struct CommandBuildContext {
    pub enchantments: EnchantmentRegistry,
}

/// Upstream `CommandDispatcher<ClientSuggestionProvider>`: the seam keeps the
/// registered tree and the registry the resource argument resolves against.
pub struct CommandDispatcher {
    pub root: Vec<CommandNode>,
    pub enchantments: Option<EnchantmentRegistry>,
}

impl CommandDispatcher {
    pub fn new() -> CommandDispatcher {
        CommandDispatcher { root: Vec::new(), enchantments: None }
    }
    /// Upstream `dispatcher.register(node)`.
    pub fn register(&mut self, node: CommandNode) {
        self.root.push(node);
    }

    /// Upstream `dispatcher.execute(reader, source)`.
    pub fn execute(
        &self,
        reader: &mut StringReader,
        al: &mut AutoLectern,
        source: &mut FakeCommandSource,
    ) -> Result<i32, CommandSyntaxException> {
        let word = if reader.can_read() {
            reader.read_unquoted_string()
        } else {
            return Err(CommandSyntaxException::new("Unknown command"));
        };
        let node = match self.root.iter().find(|n| matches!(n.kind, CommandNodeKind::Literal) && n.name == word) {
            Some(n) => n,
            None => return Err(CommandSyntaxException::new(format!("Unknown command: {}", word))),
        };
        let mut ctx = CommandContext::new();
        Self::walk(node, reader, &mut ctx, al, source, self.enchantments.as_ref().unwrap())
    }

    fn walk(
        node: &CommandNode,
        reader: &mut StringReader,
        ctx: &mut CommandContext,
        al: &mut AutoLectern,
        source: &mut FakeCommandSource,
        reg: &EnchantmentRegistry,
    ) -> Result<i32, CommandSyntaxException> {
        if reader.can_read() {
            reader.skip_whitespace();
            for child in &node.children {
                let save = reader.cursor;
                let matched = match &child.kind {
                    CommandNodeKind::Literal => {
                        if !reader.can_read() {
                            false
                        } else {
                            reader.read_unquoted_string() == child.name
                        }
                    }
                    CommandNodeKind::Argument(ty) => {
                        Self::parse_argument(&child.name, ty, reader, ctx, reg).is_ok()
                    }
                };
                if matched {
                    match Self::walk(child, reader, ctx, al, source, reg) {
                        Ok(v) => return Ok(v),
                        Err(e) => {
                            reader.cursor = save;
                            return Err(e);
                        }
                    }
                }
                reader.cursor = save;
            }
            return Err(CommandSyntaxException::new(format!(
                "Incorrect argument for command: {}",
                node.name
            )));
        }
        match &node.executes {
            Some(f) => Ok(f(al, source, ctx)),
            None => Err(CommandSyntaxException::new(format!(
                "Expected argument for command: {}",
                node.name
            ))),
        }
    }

    fn parse_argument(
        name: &str,
        ty: &ArgumentType,
        reader: &mut StringReader,
        ctx: &mut CommandContext,
        reg: &EnchantmentRegistry,
    ) -> Result<(), CommandSyntaxException> {
        match ty {
            ArgumentType::Integer { min, max } => {
                let start = reader.cursor;
                while reader.can_read() {
                    let c = reader.input.as_bytes()[reader.cursor] as char;
                    if c.is_ascii_digit() || (c == '-' && reader.cursor == start) {
                        reader.cursor += 1;
                    } else {
                        break;
                    }
                }
                let raw = &reader.input[start..reader.cursor];
                if raw.is_empty() || raw == "-" {
                    reader.cursor = start;
                    return Err(CommandSyntaxException::new("Expected integer"));
                }
                let v: i32 = raw.parse().map_err(|_| {
                    reader.cursor = start;
                    CommandSyntaxException::new(format!("Invalid integer {}", raw))
                })?;
                if v < *min || v > *max {
                    reader.cursor = start;
                    return Err(CommandSyntaxException::new(format!(
                        "Integer must be between {} and {}, but found {}",
                        min, max, v
                    )));
                }
                ctx.args.insert(name.to_string(), ArgValue::Int(v));
                Ok(())
            }
            ArgumentType::EnchantmentResource => {
                let start = reader.cursor;
                let raw = reader.read_unquoted_string();
                let id = match Identifier::parse(&raw) {
                    Ok(id) => id,
                    Err(_) => {
                        reader.cursor = start;
                        return Err(CommandSyntaxException::new(format!("Invalid identifier {}", raw)));
                    }
                };
                let value = match reg.entries.get(&id.0) {
                    Some(e) => e.clone(),
                    None => {
                        reader.cursor = start;
                        return Err(CommandSyntaxException::new(format!("Unknown enchantment '{}'", raw)));
                    }
                };
                ctx.args.insert(
                    name.to_string(),
                    ArgValue::Enchantment(EnchantmentHolder { identifier: id, value }),
                );
                Ok(())
            }
        }
    }
}

// ----- FakeCommandSource -----

/// Upstream `FakeCommandSource extends ClientSuggestionProvider`. It carries
/// the client instance; `customSuggestion` returns `Suggestions.empty()`
/// (the port has no suggestion machinery, so the override is a no-op).
pub struct FakeCommandSource {
    pub mc: MinecraftSeam,
}

impl FakeCommandSource {
    pub fn new(mc: MinecraftSeam) -> FakeCommandSource {
        FakeCommandSource { mc }
    }

    /// Upstream `sendMessage(Component)` (`player.sendSystemMessage`).
    pub fn send_message(&mut self, message: Component) {
        if let Some(plr) = &mut self.mc.player {
            plr.send_system_message(message);
        }
    }

    /// Upstream `getOnlinePlayerNames()`.
    pub fn get_online_player_names(&self) -> Vec<String> {
        self.mc.online_players.clone()
    }
}

// ----- ClientCommandManager -----

/// Upstream `ClientCommandManager` (static client-side command registry).
pub struct ClientCommandManager;

impl ClientCommandManager {
    fn registry() -> &'static std::sync::Mutex<std::collections::HashSet<String>> {
        use std::sync::Mutex;
        static REGISTRY: std::sync::OnceLock<Mutex<std::collections::HashSet<String>>> = std::sync::OnceLock::new();
        REGISTRY.get_or_init(|| Mutex::new(std::collections::HashSet::new()))
    }

    /// Upstream `clearClientSideCommands()`.
    pub fn clear_client_side_commands() {
        Self::registry().lock().unwrap().clear();
    }

    /// Upstream `addClientSideCommand(name)`.
    pub fn add_client_side_command(name: &str) {
        Self::registry().lock().unwrap().insert(name.to_string());
    }

    /// Upstream `isClientSideCommand(name)`.
    pub fn is_client_side_command(name: &str) -> bool {
        Self::registry().lock().unwrap().contains(name)
    }

    /// Upstream `sendError(Component)` (message goes through the chat seam;
    /// upstream reads it off `Minecraft.getInstance()`).
    pub fn send_error(source: &mut FakeCommandSource, error: Component) {
        let mut colored = error;
        colored.color = Some(ChatFormatting::Red);
        Self::send_feedback(source, colored);
    }

    /// Upstream `sendFeedback(Component)`.
    pub fn send_feedback(source: &mut FakeCommandSource, message: Component) {
        source.mc.chat.add_client_system_message(message);
    }

    /// Upstream `executeCommand(Minecraft, StringReader, String)`. The generic
    /// `Exception` catch does not map to Rust (no runtime exceptions in the
    /// port), so only the `CommandSyntaxException` path ports.
    pub fn execute_command(
        source: &mut FakeCommandSource,
        reader: &mut StringReader,
        command: &str,
        al: &mut AutoLectern,
        dispatcher: &CommandDispatcher,
    ) {
        if source.mc.player.is_none() {
            return;
        }
        match dispatcher.execute(reader, al, source) {
            Ok(_) => {}
            Err(e) => {
                Self::send_error(source, Component::literal(e.raw_message.clone()));
                if let Some(input) = &e.input {
                    if e.cursor >= 0 {
                        let cursor = (e.cursor as usize).min(input.len());
                        let mut text = Component::literal("")
                            .with_style(ChatFormatting::Gray)
                            .with_click_event(ClickEvent::SuggestCommand(command.to_string()));
                        if cursor > 10 {
                            text = text.append(Component::literal("..."));
                        }
                        text = text.append(Component::literal(input[..cursor].to_string()));
                        if cursor < input.len() {
                            text = text
                                .append(Component::literal(input[cursor..].to_string()))
                                .with_style(ChatFormatting::Red)
                                .with_style(ChatFormatting::Underline);
                        }
                        text = text
                            .append(Component::literal("command.context.here"))
                            .with_style(ChatFormatting::Red)
                            .with_style(ChatFormatting::Italic);
                        Self::send_error(source, text);
                    }
                }
            }
        }
    }
}

// ----- AutoLec (the command tree) -----

/// Upstream `sys.exe.al.commands.AutoLec`.
pub struct AutoLec;

fn prefixed(label: &str, color: ChatFormatting) -> Component {
    Component::literal("[Auto Lectern] ")
        .with_style(ChatFormatting::Yellow)
        .append(Component::literal(label).with_style(color))
}

fn chat_block_message(source: &mut FakeCommandSource, tail: &str, color: ChatFormatting) {
    // Upstream start sends this straight through the chat hud
    // (`mc.gui.hud.getChat().addClientSystemMessage`).
    source.mc.chat.add_client_system_message(prefixed(tail, color));
}

/// Upstream `AutoLec.register(dispatcher, registryAccess)`.
impl AutoLec {
    pub fn register(dispatcher: &mut CommandDispatcher, registry_access: &CommandBuildContext) {
        ClientCommandManager::add_client_side_command("autolec");
        dispatcher.enchantments = Some(registry_access.enchantments.clone());

        let mut root = literal("autolec");
        root = root.then(literal("start").executes(Box::new(|al, src, _ctx| {
            if al.get_state() != ALState::Stopped {
                chat_block_message(src, "Please stop before starting again.", ChatFormatting::Red);
                return 0;
            }
            al.set_state(ALState::Starting);
            0
        })));
        root = root.then(literal("stop").executes(Box::new(|al, src, _ctx| {
            if al.get_state() == ALState::Stopped {
                src.send_message(prefixed("Already stopped.", ChatFormatting::Red));
                return 0;
            }
            al.set_state(ALState::Stopping);
            0
        })));
        root = root.then(literal("sync").then(literal("item").executes(Box::new(|al, src, _ctx| {
            al.item_sync = !al.item_sync;
            src.send_message(prefixed(
                &format!("Item Sync is now {}", if al.item_sync { "ON" } else { "OFF" }),
                ChatFormatting::White,
            ));
            0
        }))));
        root = root.then(literal("breakCooldown").executes(Box::new(|al, src, _ctx| {
            al.break_cooldown = !al.break_cooldown;
            src.send_message(prefixed(
                &format!("Break cooldown is now {}", if al.break_cooldown { "ON" } else { "OFF" }),
                ChatFormatting::White,
            ));
            0
        })));
        let mut auto_trade = literal("autoTrade");
        for (name, mode) in [
            ("ENCHANT", ALAutoTrade::Enchant),
            ("CHEAPEST", ALAutoTrade::Cheapest),
            ("OFF", ALAutoTrade::Off),
        ] {
            auto_trade = auto_trade.then(literal(name).executes(Box::new(move |al, src, _ctx| {
                al.auto_trade = mode;
                src.send_message(prefixed(
                    &format!("Auto Trading Mode is now set to {}.", name),
                    ChatFormatting::White,
                ));
                0
            })));
        }
        root = root.then(auto_trade);
        root = root.then(literal("log").executes(Box::new(|al, src, _ctx| {
            al.log_trade = !al.log_trade;
            src.send_message(prefixed(
                &format!("Logging is now {}", if al.log_trade { "ON" } else { "OFF" }),
                ChatFormatting::White,
            ));
            0
        })));
        root = root.then(literal("preBreak").executes(Box::new(|al, src, _ctx| {
            al.pre_breaking = !al.pre_breaking;
            src.send_message(prefixed(
                &format!("Pre breaking is now {}", if al.pre_breaking { "ON" } else { "OFF" }),
                ChatFormatting::White,
            ));
            0
        })));
        root = root.then(literal("preserveTool").executes(Box::new(|al, src, _ctx| {
            al.preserve_tool = !al.preserve_tool;
            src.send_message(prefixed(
                &format!("Tool preserving is now {}", if al.preserve_tool { "ON" } else { "OFF" }),
                ChatFormatting::White,
            ));
            0
        })));
        root = root.then(Self::create_add_goal_subcommand());
        root = root.then(literal("clear").executes(Box::new(|al, src, _ctx| {
            al.get_goals_mut().clear();
            al.increment_uuid();
            src.send_message(prefixed("All goals removed.", ChatFormatting::Green));
            0
        })));
        let index_arg = argument("index", ArgumentType::Integer { min: 0, max: i32::MAX })
            .executes(Box::new(|al, src, ctx| {
                Self::remove_goal(al, src, ctx.get_integer("index"), -1)
            }))
            .then(argument("uuid", ArgumentType::Integer { min: 0, max: i32::MAX }).executes(
                Box::new(|al, src, ctx| {
                    Self::remove_goal(al, src, ctx.get_integer("index"), ctx.get_integer("uuid"))
                }),
            ));
        root = root.then(literal("remove").then(index_arg));
        root = root.then(literal("autoRemove").executes(Box::new(|al, src, _ctx| {
            al.auto_remove = !al.auto_remove;
            src.send_message(prefixed(
                &format!("Auto remove is now {}", if al.auto_remove { "ON" } else { "OFF" }),
                ChatFormatting::White,
            ));
            0
        })));
        root = root.then(literal("list").executes(Box::new(|al, src, _ctx| {
            Self::list_goals(al, src);
            0
        })));

        dispatcher.register(root);
    }

    /// Upstream `createLvlSubCommand(arg, has_enchantment)`.
    fn create_lvl_sub_command(arg: CommandNode, has_enchantment: bool) -> CommandNode {
        arg.then(Self::create_price_sub_command(literal("min"), has_enchantment, -1, 0))
            .then(Self::create_price_sub_command(literal("max"), has_enchantment, 0, -1))
            .then(Self::create_price_sub_command(literal("any"), has_enchantment, -1, -1))
            .then(
                argument("minLevel", ArgumentType::Integer { min: 0, max: i32::MAX }).then(
                    Self::create_price_sub_command(
                        argument("maxLevel", ArgumentType::Integer { min: 0, max: i32::MAX }),
                        has_enchantment,
                        -2,
                        0,
                    ),
                ),
            )
    }

    /// Upstream `addToGoal(AL, ctx, enchantment, minLvl, maxLvl, minPrice, maxPrice)`.
    fn add_to_goal(
        al: &mut AutoLectern,
        src: &mut FakeCommandSource,
        ctx: &CommandContext,
        has_enchantment: bool,
        min_lvl: i32,
        max_lvl: i32,
        min_price: i32,
        max_price: i32,
    ) {
        let (new_min_lvl, new_max_lvl) = if min_lvl == -2 {
            (ctx.get_integer("minLevel"), ctx.get_integer("maxLevel"))
        } else {
            (min_lvl, max_lvl)
        };
        // Upstream `assert world != null` (the command source requires a level).
        let world = match src.mc.level.as_ref() {
            Some(w) => w,
            None => return,
        };
        let enchantment = if has_enchantment { ctx.get_enchantment("enchantment") } else { None };
        match enchantment {
            Some(h) => {
                al.get_goals_mut().push(crate::goal::ALGoal {
                    enchant: Some(h.identifier),
                    lvl_min: new_min_lvl,
                    lvl_max: new_max_lvl,
                    price_min: min_price,
                    price_max: max_price,
                });
            }
            None => {
                for any_enchant in &world.tradeable_tag {
                    al.get_goals_mut().push(crate::goal::ALGoal {
                        enchant: Some(any_enchant.clone()),
                        lvl_min: new_min_lvl,
                        lvl_max: new_max_lvl,
                        price_min: min_price,
                        price_max: max_price,
                    });
                }
            }
        }
        al.increment_uuid();
    }

    fn add_goal_exec(
        has_enchantment: bool,
        min_lvl: i32,
        max_lvl: i32,
        min_price: i32,
        max_price: i32,
    ) -> CommandExec {
        Box::new(move |al, src, ctx| {
            let (min_price, max_price) = if min_price == i32::MIN {
                (ctx.get_integer("minPrice"), ctx.get_integer("maxPrice"))
            } else {
                (min_price, max_price)
            };
            Self::add_to_goal(al, src, ctx, has_enchantment, min_lvl, max_lvl, min_price, max_price);
            0
        })
    }

    /// Upstream `createPriceSubCommand(arg, has_enchantment, minLvl, maxLvl)`.
    fn create_price_sub_command(
        arg: CommandNode,
        has_enchantment: bool,
        min_lvl: i32,
        max_lvl: i32,
    ) -> CommandNode {
        arg.then(literal("min").executes(Self::add_goal_exec(has_enchantment, min_lvl, max_lvl, -1, 0)))
            .then(literal("max").executes(Self::add_goal_exec(has_enchantment, min_lvl, max_lvl, 0, -1)))
            .then(literal("any").executes(Self::add_goal_exec(has_enchantment, min_lvl, max_lvl, -1, -1)))
            .then(
                argument("minPrice", ArgumentType::Integer { min: 0, max: i32::MAX }).then(
                    argument("maxPrice", ArgumentType::Integer { min: 0, max: i32::MAX }).executes(
                        Self::add_goal_exec(has_enchantment, min_lvl, max_lvl, i32::MIN, i32::MIN),
                    ),
                ),
            )
    }

    /// Upstream `createAddGoalSubcommand(registryAccess)`.
    fn create_add_goal_subcommand() -> CommandNode {
        let sub_cmd = literal("add");
        let sub_cmd = sub_cmd.then(Self::create_lvl_sub_command(
            argument("enchantment", ArgumentType::EnchantmentResource),
            true,
        ));
        Self::create_lvl_sub_command(sub_cmd, false)
    }

    /// Upstream `removeGoal(src, index, uuid)`.
    fn remove_goal(al: &mut AutoLectern, src: &mut FakeCommandSource, index: i32, uuid: i32) -> i32 {
        if uuid != -1 && uuid != al.get_uuid() {
            src.send_message(prefixed(
                "Command Expired.\nType \"/autolec list\" then choose again.",
                ChatFormatting::Red,
            ));
            src.mc.chat.reset_chat_scroll();
            return 0;
        }
        let goals = al.get_goals_mut();
        let max = goals.len() as i32 - 1;
        if max >= index {
            let last = goals.pop().unwrap();
            if index != max {
                goals[index as usize] = last;
            }
            al.increment_uuid();
            Self::list_goals(al, src);
            src.mc.chat.reset_chat_scroll();
            return 0;
        }
        src.send_message(prefixed("Index out of bounds.", ChatFormatting::Red));
        src.mc.chat.reset_chat_scroll();
        0
    }

    /// Upstream `enchantLvlInfo(min, max)`.
    fn enchant_lvl_info(min: i32, max: i32) -> String {
        if min == -1 {
            if max == -1 {
                " any level,".to_string()
            } else {
                " lowest level,".to_string()
            }
        } else if max == -1 {
            " max level,".to_string()
        } else {
            format!(" level from {} to {},", min, max)
        }
    }

    /// Upstream `priceInfo(min, max)`.
    fn price_info(min: i32, max: i32) -> String {
        if min == -1 {
            if max == -1 {
                " any price.".to_string()
            } else {
                " cheapest.".to_string()
            }
        } else if max == -1 {
            " most expensive.".to_string()
        } else {
            format!(" from {} to {} emeralds.", min, max)
        }
    }

    /// Upstream `listGoals(source)`.
    fn list_goals(al: &AutoLectern, src: &mut FakeCommandSource) {
        src.send_message(prefixed("Goals:", ChatFormatting::White));
        let mut rows: Vec<Component> = Vec::new();
        {
            // Upstream `assert world != null`.
            let world = match src.mc.level.as_ref() {
                Some(w) => w,
                None => return,
            };
            let mut i = 0;
            for goal in al.get_goals() {
                let enchant = match &goal.enchant {
                    Some(id) => AutoLectern::enchant_from_identifier(world, id),
                    None => None,
                };
                let Some(enchant) = enchant else { continue };
                let mut body = Component::literal(enchant.description.clone())
                    .with_style(ChatFormatting::White)
                    .append(Component::literal(format!(
                        "{}{}",
                        Self::enchant_lvl_info(goal.lvl_min, goal.lvl_max),
                        Self::price_info(goal.price_min, goal.price_max)
                    )));
                body = body
                    .append(
                        Component::literal(" [REMOVE]").with_click_event(ClickEvent::RunCommand(format!(
                            "/autolec remove {} {}",
                            i,
                            al.get_uuid()
                        ))),
                    )
                    .with_style(ChatFormatting::Red);
                rows.push(
                    Component::literal(format!("[{}] ", i))
                        .with_style(ChatFormatting::Yellow)
                        .append(body),
                );
                i += 1;
            }
        }
        for msg in rows {
            src.send_message(msg);
        }
    }
}
