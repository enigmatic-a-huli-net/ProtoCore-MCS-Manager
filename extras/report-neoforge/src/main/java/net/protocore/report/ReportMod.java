package net.protocore.report;

import com.mojang.brigadier.CommandDispatcher;
import com.mojang.brigadier.arguments.StringArgumentType;
import com.mojang.brigadier.context.CommandContext;
import net.minecraft.ChatFormatting;
import net.minecraft.advancements.Advancement;
import net.minecraft.advancements.AdvancementHolder;
import net.minecraft.advancements.AdvancementProgress;
import net.minecraft.advancements.AdvancementRequirements;
import net.minecraft.advancements.AdvancementRewards;
import net.minecraft.advancements.AdvancementType;
import net.minecraft.advancements.CriteriaTriggers;
import net.minecraft.advancements.Criterion;
import net.minecraft.advancements.DisplayInfo;
import net.minecraft.advancements.critereon.ImpossibleTrigger;
import net.minecraft.commands.CommandSourceStack;
import net.minecraft.commands.Commands;
import net.minecraft.core.component.DataComponents;
import net.minecraft.network.chat.Component;
import net.minecraft.network.chat.MutableComponent;
import net.minecraft.network.protocol.game.ClientboundUpdateAdvancementsPacket;
import net.minecraft.resources.ResourceLocation;
import net.minecraft.server.MinecraftServer;
import net.minecraft.server.level.ServerPlayer;
import net.minecraft.world.Container;
import net.minecraft.world.SimpleContainer;
import net.minecraft.world.SimpleMenuProvider;
import net.minecraft.world.entity.player.Inventory;
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.inventory.ChestMenu;
import net.minecraft.world.inventory.ClickType;
import net.minecraft.world.inventory.MenuType;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;
import net.minecraft.world.item.component.ItemLore;
import net.neoforged.bus.api.IEventBus;
import net.neoforged.bus.api.SubscribeEvent;
import net.neoforged.fml.common.Mod;
import net.neoforged.neoforge.common.NeoForge;
import net.neoforged.neoforge.event.RegisterCommandsEvent;
import net.neoforged.neoforge.event.ServerChatEvent;
import net.neoforged.neoforge.event.entity.player.PlayerEvent;
import net.neoforged.neoforge.event.server.ServerStartedEvent;
import net.neoforged.neoforge.event.tick.ServerTickEvent;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Optional;
import java.util.Set;
import java.util.UUID;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ConcurrentLinkedQueue;

/**
 * Баг-трекер ProtoCore для серверов NeoForge. Работает только на сервере:
 * меню — обычный сундук, напоминание — тост «достижения», игрокам ничего ставить не нужно.
 */
@Mod("protocore_report")
public final class ReportMod {

    private enum Step { TYPE, TARGET, TEXT, IMAGE }

    private static final class Session {
        final Store.Draft draft = new Store.Draft();
        Step step = Step.TYPE;
        String world = "";
        double x, y, z;
        final long started = System.currentTimeMillis();
    }

    private final Settings settings = new Settings();
    private final Map<UUID, Session> sessions = new ConcurrentHashMap<>();
    private final Set<UUID> muted = Collections.newSetFromMap(new ConcurrentHashMap<>());
    /** Действия на следующий тик (нельзя открывать новое окно прямо из клика). */
    private final ConcurrentLinkedQueue<Runnable> later = new ConcurrentLinkedQueue<>();
    private final Map<Long, List<Runnable>> delayed = new ConcurrentHashMap<>();
    private MinecraftServer server;
    private File reportsDir;
    private Store store;
    private long lastToast = 0;
    private long tick = 0;

    private static final ResourceLocation HINT_ID = ResourceLocation.fromNamespaceAndPath("protocore_report", "hint");

    public ReportMod(IEventBus modBus) {
        NeoForge.EVENT_BUS.register(this);
    }

    // ===================================================================== жизненный цикл

    @SubscribeEvent
    public void onStarted(ServerStartedEvent e) {
        server = e.getServer();
        File root = server.getServerDirectory().toFile().getAbsoluteFile();
        reportsDir = new File(root, "reports");
        //noinspection ResultOfMethodCallIgnored
        reportsDir.mkdirs();
        store = new Store(reportsDir);
        loadMuted();
        settings.reloadIfChanged(settingsFile());
    }

    @SubscribeEvent
    public void onTick(ServerTickEvent.Post e) {
        tick++;
        Runnable r;
        while ((r = later.poll()) != null) {
            r.run();
        }
        List<Runnable> due = delayed.remove(tick);
        if (due != null) {
            due.forEach(Runnable::run);
        }
        if (tick % 100 == 0 && reportsDir != null) {
            settings.reloadIfChanged(settingsFile());
            sessions.values().removeIf(s -> System.currentTimeMillis() - s.started > 600_000L);
        }
    }

    private void runLater(long ticks, Runnable r) {
        delayed.computeIfAbsent(tick + Math.max(1, ticks), k -> new ArrayList<>()).add(r);
    }

    @SubscribeEvent
    public void onLogout(PlayerEvent.PlayerLoggedOutEvent e) {
        sessions.remove(e.getEntity().getUUID());
    }

    private File settingsFile() {
        return new File(reportsDir, "settings.json");
    }

    // ===================================================================== тексты и права

    private String m(String ru, String en) {
        return settings.en() ? en : ru;
    }

    private static MutableComponent prefix() {
        return Component.literal("[").withStyle(ChatFormatting.DARK_PURPLE)
                .append(Component.literal("Report").withStyle(ChatFormatting.LIGHT_PURPLE))
                .append(Component.literal("] ").withStyle(ChatFormatting.DARK_PURPLE));
    }

    private void say(ServerPlayer p, String text, ChatFormatting color) {
        p.sendSystemMessage(prefix().append(Component.literal(text).withStyle(color)));
    }

    private String typeName(String t) {
        switch (t) {
            case "feedback":
                return m("Отзыв на механику", "Feedback on a mechanic");
            case "idea":
                return m("Идея для улучшения", "Improvement idea");
            default:
                return m("Баг", "Bug");
        }
    }

    private boolean isOp(ServerPlayer p) {
        return p.hasPermissions(2);
    }

    private boolean canReport(ServerPlayer p) {
        switch (settings.reporters) {
            case "ops":
                return isOp(p);
            case "list":
                return isOp(p) || settings.reporterList.contains(p.getGameProfile().getName().toLowerCase(Locale.ROOT));
            default:
                return true;
        }
    }

    private boolean shouldRemind(ServerPlayer p) {
        if (muted.contains(p.getUUID())) {
            return false;
        }
        switch (settings.reminderTo) {
            case "ops":
                return isOp(p);
            case "reporters":
                return canReport(p);
            default:
                return true;
        }
    }

    // ===================================================================== команды

    @SubscribeEvent
    public void onCommands(RegisterCommandsEvent e) {
        CommandDispatcher<CommandSourceStack> d = e.getDispatcher();
        d.register(Commands.literal("report")
                .executes(this::openReport)
                .then(Commands.literal("mute").executes(c -> mute(c, true)))
                .then(Commands.literal("unmute").executes(c -> mute(c, false))));
        // тип и текст одной строкой: word() в Brigadier не принимает кириллицу («баг»)
        d.register(Commands.literal("repo")
                .executes(c -> {
                    say(c.getSource().getPlayerOrException(), m("Использование: /repo <баг|отзыв|идея> <текст>", "Usage: /repo <bug|feedback|idea> <text>"), ChatFormatting.YELLOW);
                    return 0;
                })
                .then(Commands.argument("args", StringArgumentType.greedyString())
                        .suggests((c, b) -> {
                            if (!b.getRemaining().contains(" ")) {
                                for (String s : settings.en() ? new String[]{"bug", "feedback", "idea"} : new String[]{"баг", "отзыв", "идея"}) {
                                    if (s.startsWith(b.getRemainingLowerCase())) {
                                        b.suggest(s);
                                    }
                                }
                            }
                            return b.buildFuture();
                        })
                        .executes(this::quick)));
        // служебная команда менеджера (консоль)
        d.register(Commands.literal("pcmreport")
                .requires(s -> s.hasPermission(4))
                .then(Commands.literal("toast").executes(c -> {
                    remind();
                    return 1;
                }))
                .then(Commands.literal("reload").executes(c -> {
                    settings.reloadIfChanged(settingsFile());
                    return 1;
                })));
    }

    private int mute(CommandContext<CommandSourceStack> c, boolean on) throws com.mojang.brigadier.exceptions.CommandSyntaxException {
        ServerPlayer p = c.getSource().getPlayerOrException();
        if (on) {
            muted.add(p.getUUID());
        } else {
            muted.remove(p.getUUID());
        }
        saveMuted();
        say(p, on ? m("Напоминания об ошибках выключены. Включить: /report unmute", "Error reminders off. Turn on: /report unmute")
                : m("Напоминания об ошибках включены", "Error reminders on"), ChatFormatting.GRAY);
        return 1;
    }

    private boolean allowed(ServerPlayer p) {
        if (reportsDir == null) {
            return false;
        }
        settings.reloadIfChanged(settingsFile());
        if (!canReport(p)) {
            say(p, m("Отправлять репорты на этом сервере можно не всем — попроси администратора.", "Only some players can send reports here — ask an admin."), ChatFormatting.RED);
            return false;
        }
        return true;
    }

    private int openReport(CommandContext<CommandSourceStack> c) throws com.mojang.brigadier.exceptions.CommandSyntaxException {
        ServerPlayer p = c.getSource().getPlayerOrException();
        if (!allowed(p)) {
            return 0;
        }
        Session s = new Session();
        s.world = p.serverLevel().dimension().location().toString();
        s.x = p.getX();
        s.y = p.getY();
        s.z = p.getZ();
        sessions.put(p.getUUID(), s);
        openType(p);
        return 1;
    }

    private int quick(CommandContext<CommandSourceStack> c) throws com.mojang.brigadier.exceptions.CommandSyntaxException {
        ServerPlayer p = c.getSource().getPlayerOrException();
        if (!allowed(p)) {
            return 0;
        }
        if (!settings.quick) {
            say(p, m("Быстрые репорты выключены — используй /report", "Quick reports are off — use /report"), ChatFormatting.GRAY);
            return 0;
        }
        String[] parts = StringArgumentType.getString(c, "args").trim().split("\\s+", 2);
        String type = Store.normType(parts[0]);
        String text = parts.length > 1 ? parts[1].trim() : "";
        if (type == null) {
            say(p, m("Тип: баг, отзыв или идея. Пример: /repo баг падает сервер у фермы", "Type: bug, feedback or idea. Example: /repo bug server crashes at the farm"), ChatFormatting.YELLOW);
            return 0;
        }
        if (text.length() < 3) {
            say(p, m("Опиши подробнее", "Please describe it in more detail"), ChatFormatting.YELLOW);
            return 0;
        }
        Store.Draft d = new Store.Draft();
        d.type = type;
        d.text = text.length() > 2000 ? text.substring(0, 2000) : text;
        d.source = "quick";
        finish(p, d, p.serverLevel().dimension().location().toString(), p.getX(), p.getY(), p.getZ());
        return 1;
    }

    private void finish(ServerPlayer p, Store.Draft d, String world, double x, double y, double z) {
        try {
            String id = store.save(d, p.getGameProfile().getName(), p.getUUID().toString(), world, x, y, z);
            p.sendSystemMessage(prefix().append(Component.literal(m("Спасибо! Репорт отправлен: ", "Thanks! Report sent: ")).withStyle(ChatFormatting.GREEN))
                    .append(Component.literal(typeName(d.type) + " · " + id).withStyle(ChatFormatting.GRAY)));
        } catch (Exception ex) {
            say(p, m("Не удалось сохранить репорт: ", "Couldn't save the report: ") + ex.getMessage(), ChatFormatting.RED);
        }
    }

    // ===================================================================== меню (обычный сундук)

    private static ItemStack item(Item it, String name, ChatFormatting color, String... lore) {
        ItemStack s = new ItemStack(it);
        s.set(DataComponents.CUSTOM_NAME, Component.literal(name).withStyle(st -> st.withItalic(false).withColor(color)));
        List<Component> l = new ArrayList<>();
        for (String x : lore) {
            l.add(Component.literal(x).withStyle(st -> st.withItalic(false).withColor(ChatFormatting.GRAY)));
        }
        if (!l.isEmpty()) {
            s.set(DataComponents.LORE, new ItemLore(l));
        }
        return s;
    }

    /** Окно-сундук, в котором предметы — кнопки: брать их нельзя. */
    private final class ReportMenu extends ChestMenu {
        final Step step;
        final int page;

        ReportMenu(MenuType<?> type, int id, Inventory inv, Container c, int rows, Step step, int page) {
            super(type, id, inv, c, rows);
            this.step = step;
            this.page = page;
        }

        @Override
        public void clicked(int slot, int button, ClickType clickType, Player player) {
            // ничего не переносим; восстановим у клиента вид окна
            setCarried(ItemStack.EMPTY);
            sendAllDataToRemote();
            if (player instanceof ServerPlayer sp && slot >= 0 && slot < getRowCount() * 9) {
                later.add(() -> onButton(sp, this, slot));
            }
        }

        @Override
        public ItemStack quickMoveStack(Player player, int index) {
            return ItemStack.EMPTY;
        }

        @Override
        public boolean stillValid(Player player) {
            return true;
        }
    }

    private void openType(ServerPlayer p) {
        SimpleContainer c = new SimpleContainer(27);
        c.setItem(11, item(Items.REDSTONE, m("Баг", "Bug"), ChatFormatting.RED, m("Что-то работает не так,", "Something works wrong,"), m("краш, ошибка, дюп", "crash, error, dupe")));
        c.setItem(13, item(Items.WRITABLE_BOOK, m("Отзыв на механику", "Feedback on a mechanic"), ChatFormatting.YELLOW, m("Что понравилось или мешает", "What you like or what's annoying")));
        c.setItem(15, item(Items.GLOWSTONE_DUST, m("Идея для улучшения", "Improvement idea"), ChatFormatting.AQUA, m("Что добавить или изменить", "What to add or change")));
        c.setItem(26, item(Items.BARRIER, m("Отмена", "Cancel"), ChatFormatting.GRAY));
        p.openMenu(new SimpleMenuProvider((id, inv, pl) -> new ReportMenu(MenuType.GENERIC_9x3, id, inv, c, 3, Step.TYPE, 0),
                Component.literal(m("Репорт: что случилось?", "Report: what happened?"))));
    }

    private void openTarget(ServerPlayer p, int page) {
        List<Settings.Target> all = settings.targets;
        int per = 45;
        int pages = Math.max(1, (all.size() + per - 1) / per);
        int pg = Math.max(0, Math.min(page, pages - 1));
        SimpleContainer c = new SimpleContainer(54);
        for (int i = 0; i < per && pg * per + i < all.size(); i++) {
            Settings.Target t = all.get(pg * per + i);
            boolean plugin = "plugin".equals(t.kind);
            c.setItem(i, item(plugin ? Items.MAP : Items.PAPER, t.name, ChatFormatting.WHITE, plugin ? m("Плагин", "Plugin") : m("Мод", "Mod")));
        }
        if (pg > 0) {
            c.setItem(45, item(Items.ARROW, m("Назад", "Previous"), ChatFormatting.WHITE));
        }
        c.setItem(48, item(Items.GRASS_BLOCK, m("Не знаю / сам Minecraft", "Not sure / Minecraft itself"), ChatFormatting.GREEN));
        c.setItem(49, item(Items.BARRIER, m("Отмена", "Cancel"), ChatFormatting.GRAY));
        if (pg < pages - 1) {
            c.setItem(53, item(Items.ARROW, m("Дальше", "Next"), ChatFormatting.WHITE));
        }
        String title = m("К чему относится?", "What is it about?") + (pages > 1 ? " " + (pg + 1) + "/" + pages : "");
        p.openMenu(new SimpleMenuProvider((id, inv, pl) -> new ReportMenu(MenuType.GENERIC_9x6, id, inv, c, 6, Step.TARGET, pg), Component.literal(title)));
    }

    private void onButton(ServerPlayer p, ReportMenu menu, int slot) {
        Session s = sessions.get(p.getUUID());
        if (s == null || p.containerMenu != menu) {
            p.closeContainer();
            return;
        }
        if (menu.step == Step.TYPE) {
            if (slot == 26) {
                cancel(p);
                return;
            }
            String type = slot == 11 ? "bug" : slot == 13 ? "feedback" : slot == 15 ? "idea" : null;
            if (type == null) {
                return;
            }
            s.draft.type = type;
            if (settings.targets.isEmpty()) {
                askText(p, s);
            } else {
                s.step = Step.TARGET;
                openTarget(p, 0);
            }
        } else if (menu.step == Step.TARGET) {
            if (slot == 49) {
                cancel(p);
            } else if (slot == 45 && menu.page > 0) {
                openTarget(p, menu.page - 1);
            } else if (slot == 53) {
                openTarget(p, menu.page + 1);
            } else if (slot == 48) {
                s.draft.target = "minecraft";
                s.draft.targetName = "Minecraft";
                askText(p, s);
            } else if (slot < 45) {
                int i = menu.page * 45 + slot;
                if (i < settings.targets.size()) {
                    Settings.Target t = settings.targets.get(i);
                    s.draft.target = t.id;
                    s.draft.targetName = t.name;
                    askText(p, s);
                }
            }
        }
    }

    private void cancel(ServerPlayer p) {
        sessions.remove(p.getUUID());
        p.closeContainer();
        say(p, m("Репорт отменён", "Report cancelled"), ChatFormatting.GRAY);
    }

    private void askText(ServerPlayer p, Session s) {
        s.step = Step.TEXT;
        p.closeContainer();
        p.sendSystemMessage(prefix().append(Component.literal(m("Опиши проблему одним сообщением в чат.", "Describe it in one chat message.")).withStyle(ChatFormatting.YELLOW))
                .append(Component.literal(m(" Его увидит только администрация. «отмена» — отменить.", " Only staff will see it. Type 'cancel' to abort.")).withStyle(ChatFormatting.GRAY)));
    }

    // ===================================================================== чат

    @SubscribeEvent
    public void onChat(ServerChatEvent e) {
        ServerPlayer p = e.getPlayer();
        Session s = sessions.get(p.getUUID());
        if (s == null || (s.step != Step.TEXT && s.step != Step.IMAGE)) {
            return;
        }
        e.setCanceled(true);
        String msg = e.getRawText().trim();
        if (msg.equalsIgnoreCase("отмена") || msg.equalsIgnoreCase("cancel")) {
            sessions.remove(p.getUUID());
            say(p, m("Репорт отменён", "Report cancelled"), ChatFormatting.GRAY);
            return;
        }
        if (s.step == Step.TEXT) {
            if (msg.length() < 3) {
                say(p, m("Опиши чуть подробнее", "A bit more detail, please"), ChatFormatting.YELLOW);
                return;
            }
            s.draft.text = msg.length() > 2000 ? msg.substring(0, 2000) : msg;
            s.step = Step.IMAGE;
            p.sendSystemMessage(prefix().append(Component.literal(m("Есть скриншот? Вставь ссылку на картинку (Discord, Imgur…)", "Got a screenshot? Paste an image link (Discord, Imgur…)")).withStyle(ChatFormatting.YELLOW))
                    .append(Component.literal(m(" или напиши «-», чтобы отправить без него.", " or type '-' to send without one.")).withStyle(ChatFormatting.GRAY)));
            return;
        }
        if (!msg.equals("-") && !msg.equalsIgnoreCase("нет") && !msg.equalsIgnoreCase("no")) {
            if (!Store.validUrl(msg)) {
                say(p, m("Это не похоже на ссылку. Вставь ссылку https://… или «-»", "That's not a link. Paste https://… or '-'"), ChatFormatting.RED);
                return;
            }
            s.draft.imageUrl = msg.trim();
        }
        sessions.remove(p.getUUID());
        finish(p, s.draft, s.world, s.x, s.y, s.z);
    }

    // ===================================================================== напоминание

    private void remind() {
        if (!settings.reminder || server == null) {
            return;
        }
        long now = System.currentTimeMillis();
        if (now - lastToast < settings.cooldownSec * 1000L) {
            return;
        }
        lastToast = now;
        String text = settings.reminderText.isEmpty() ? m("Ошибка? Сообщи: /report", "Error? Report it: /report") : settings.reminderText;
        List<ServerPlayer> targets = new ArrayList<>();
        for (ServerPlayer p : server.getPlayerList().getPlayers()) {
            if (shouldRemind(p)) {
                targets.add(p);
            }
        }
        if (targets.isEmpty()) {
            return;
        }
        ClientboundUpdateAdvancementsPacket show = null;
        try {
            Criterion<?> crit = CriteriaTriggers.IMPOSSIBLE.createCriterion(new ImpossibleTrigger.TriggerInstance());
            AdvancementRequirements req = AdvancementRequirements.allOf(List.of("t"));
            DisplayInfo display = new DisplayInfo(new ItemStack(Items.WRITABLE_BOOK), Component.literal(text), Component.literal("/report"),
                    Optional.empty(), AdvancementType.TASK, true, false, true);
            Advancement adv = new Advancement(Optional.of(ResourceLocation.withDefaultNamespace("story/root")), Optional.of(display),
                    AdvancementRewards.EMPTY, Map.of("t", crit), req, false, Optional.empty());
            AdvancementProgress progress = new AdvancementProgress();
            progress.update(req);
            progress.grantProgress("t");
            show = new ClientboundUpdateAdvancementsPacket(false, List.of(new AdvancementHolder(HINT_ID, adv)), Set.of(), Map.of(HINT_ID, progress));
        } catch (Throwable ignored) {
            // тост не собрался — остаётся надпись над хотбаром
        }
        for (ServerPlayer p : targets) {
            p.displayClientMessage(Component.literal(text).withStyle(ChatFormatting.LIGHT_PURPLE), true);
            if (show != null) {
                p.connection.send(show);
            }
        }
        if (show != null) {
            ClientboundUpdateAdvancementsPacket hide = new ClientboundUpdateAdvancementsPacket(false, List.of(), Set.of(HINT_ID), Map.of());
            runLater(40, () -> {
                for (ServerPlayer p : targets) {
                    if (!p.hasDisconnected()) {
                        p.connection.send(hide);
                    }
                }
            });
        }
    }

    // ===================================================================== /report mute

    private File mutedFile() {
        return new File(reportsDir, ".muted.txt");
    }

    private void loadMuted() {
        try {
            if (mutedFile().isFile()) {
                for (String l : Files.readAllLines(mutedFile().toPath(), StandardCharsets.UTF_8)) {
                    try {
                        muted.add(UUID.fromString(l.trim()));
                    } catch (IllegalArgumentException ignored) {
                        // мусор пропускаем
                    }
                }
            }
        } catch (Exception ignored) {
            // нет файла
        }
    }

    private void saveMuted() {
        try {
            List<String> lines = new ArrayList<>();
            for (UUID u : muted) {
                lines.add(u.toString());
            }
            Files.write(mutedFile().toPath(), lines, StandardCharsets.UTF_8);
        } catch (Exception ignored) {
            // не критично
        }
    }
}
