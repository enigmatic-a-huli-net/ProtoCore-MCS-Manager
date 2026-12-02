package net.protocore.report;

import net.md_5.bungee.api.ChatMessageType;
import net.md_5.bungee.api.chat.TextComponent;
import org.bukkit.Bukkit;
import org.bukkit.ChatColor;
import org.bukkit.Location;
import org.bukkit.Material;
import org.bukkit.NamespacedKey;
import org.bukkit.advancement.Advancement;
import org.bukkit.advancement.AdvancementProgress;
import org.bukkit.command.Command;
import org.bukkit.command.CommandSender;
import org.bukkit.command.ConsoleCommandSender;
import org.bukkit.entity.Player;
import org.bukkit.event.EventHandler;
import org.bukkit.event.EventPriority;
import org.bukkit.event.Listener;
import org.bukkit.event.inventory.InventoryClickEvent;
import org.bukkit.event.inventory.InventoryDragEvent;
import org.bukkit.event.player.AsyncPlayerChatEvent;
import org.bukkit.event.player.PlayerQuitEvent;
import org.bukkit.inventory.Inventory;
import org.bukkit.inventory.InventoryHolder;
import org.bukkit.inventory.ItemStack;
import org.bukkit.inventory.meta.ItemMeta;
import org.bukkit.plugin.java.JavaPlugin;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.UUID;
import java.util.concurrent.ConcurrentHashMap;

/**
 * Баг-трекер ProtoCore: /report (меню), /repo (быстро), напоминание об ошибках.
 * Репорты пишутся в папку reports/ сервера и смотрятся в ProtoCore-MCS-Manager.
 */
public final class ReportPlugin extends JavaPlugin implements Listener {

    private enum Step { TYPE, TARGET, TEXT, IMAGE }

    private static final class Session {
        final Store.Draft draft = new Store.Draft();
        Step step = Step.TYPE;
        int page = 0;
        String world = "";
        double x, y, z;
        long started = System.currentTimeMillis();
    }

    /** Отличает наши окна от чужих. */
    private static final class Menu implements InventoryHolder {
        final Step step;
        final int page;
        Inventory inv;

        Menu(Step step, int page) {
            this.step = step;
            this.page = page;
        }

        @Override
        public Inventory getInventory() {
            return inv;
        }
    }

    private final Settings settings = new Settings();
    private final Map<UUID, Session> sessions = new ConcurrentHashMap<>();
    private final Set<UUID> muted = Collections.newSetFromMap(new ConcurrentHashMap<>());
    private File serverDir;
    private File reportsDir;
    private Store store;
    private long lastToast = 0;
    private Advancement hint;
    private String hintText = "";

    @Override
    public void onEnable() {
        serverDir = getDataFolder().getAbsoluteFile().getParentFile().getParentFile();
        reportsDir = new File(serverDir, "reports");
        //noinspection ResultOfMethodCallIgnored
        reportsDir.mkdirs();
        store = new Store(reportsDir);
        loadMuted();
        settings.reloadIfChanged(settingsFile());
        getServer().getPluginManager().registerEvents(this, this);
        // настройки из менеджера применяются на лету
        getServer().getScheduler().runTaskTimerAsynchronously(this, () -> settings.reloadIfChanged(settingsFile()), 100L, 100L);
        // брошенные на полпути репорты (игрок ушёл писать и забыл) — через 10 минут забываем
        getServer().getScheduler().runTaskTimer(this, () -> sessions.values().removeIf(s -> System.currentTimeMillis() - s.started > 600_000L), 1200L, 1200L);
        // эту строку ищет менеджер: плагин загрузился и /report работает
        getLogger().info("[ProtoCore Report] ready");
    }

    @Override
    public void onDisable() {
        removeHint();
    }

    private File settingsFile() {
        return new File(reportsDir, "settings.json");
    }

    // ===================================================================== тексты

    private String m(String ru, String en) {
        return settings.en() ? en : ru;
    }

    private static final String P = ChatColor.DARK_PURPLE + "[" + ChatColor.LIGHT_PURPLE + "Report" + ChatColor.DARK_PURPLE + "] " + ChatColor.RESET;

    private void say(CommandSender s, String text) {
        s.sendMessage(P + text);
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

    // ===================================================================== права

    private boolean canReport(Player p) {
        if (!p.hasPermission("protocore.report.use")) {
            return false;
        }
        switch (settings.reporters) {
            case "ops":
                return p.isOp();
            case "list":
                return p.isOp() || settings.reporterList.contains(p.getName().toLowerCase(Locale.ROOT));
            default:
                return true;
        }
    }

    private boolean shouldRemind(Player p) {
        if (muted.contains(p.getUniqueId())) {
            return false;
        }
        switch (settings.reminderTo) {
            case "ops":
                return p.isOp();
            case "reporters":
                return canReport(p);
            default:
                return true;
        }
    }

    // ===================================================================== команды

    @Override
    public boolean onCommand(CommandSender sender, Command cmd, String label, String[] args) {
        String name = cmd.getName().toLowerCase(Locale.ROOT);
        if (name.equals("pcmreport")) {
            return adminCommand(sender, args);
        }
        if (!(sender instanceof Player)) {
            sender.sendMessage(m("Команда только для игроков", "Players only"));
            return true;
        }
        Player p = (Player) sender;
        settings.reloadIfChanged(settingsFile());
        if (name.equals("report") && args.length > 0 && (args[0].equalsIgnoreCase("mute") || args[0].equalsIgnoreCase("unmute"))) {
            boolean mute = args[0].equalsIgnoreCase("mute") ? !muted.contains(p.getUniqueId()) : false;
            if (mute) {
                muted.add(p.getUniqueId());
            } else {
                muted.remove(p.getUniqueId());
            }
            saveMuted();
            say(p, mute ? m("Напоминания об ошибках выключены. Включить: /report unmute", "Error reminders off. Turn on: /report unmute")
                    : m("Напоминания об ошибках включены", "Error reminders on"));
            return true;
        }
        if (!canReport(p)) {
            say(p, ChatColor.RED + m("Отправлять репорты на этом сервере можно не всем — попроси администратора.", "Only some players can send reports here — ask an admin."));
            return true;
        }
        if (name.equals("repo")) {
            return quick(p, args);
        }
        Session s = new Session();
        Location l = p.getLocation();
        s.world = l.getWorld() != null ? l.getWorld().getName() : "";
        s.x = l.getX();
        s.y = l.getY();
        s.z = l.getZ();
        sessions.put(p.getUniqueId(), s);
        openType(p);
        return true;
    }

    @Override
    public List<String> onTabComplete(CommandSender sender, Command cmd, String alias, String[] args) {
        String name = cmd.getName().toLowerCase(Locale.ROOT);
        if (name.equals("repo") && args.length == 1) {
            List<String> o = settings.en() ? Arrays.asList("bug", "feedback", "idea") : Arrays.asList("баг", "отзыв", "идея");
            List<String> out = new ArrayList<>();
            for (String x : o) {
                if (x.startsWith(args[0].toLowerCase(Locale.ROOT))) {
                    out.add(x);
                }
            }
            return out;
        }
        if (name.equals("report") && args.length == 1) {
            return Arrays.asList("mute", "unmute");
        }
        return Collections.emptyList();
    }

    private boolean quick(Player p, String[] args) {
        if (!settings.quick) {
            say(p, m("Быстрые репорты выключены — используй /report", "Quick reports are off — use /report"));
            return true;
        }
        String type = args.length > 0 ? Store.normType(args[0]) : null;
        if (type == null || args.length < 2) {
            say(p, m("Использование: /repo <баг|отзыв|идея> <текст>", "Usage: /repo <bug|feedback|idea> <text>"));
            return true;
        }
        String text = String.join(" ", Arrays.copyOfRange(args, 1, args.length)).trim();
        if (text.length() < 3) {
            say(p, m("Опиши подробнее", "Please describe it in more detail"));
            return true;
        }
        Store.Draft d = new Store.Draft();
        d.type = type;
        d.text = text.length() > 2000 ? text.substring(0, 2000) : text;
        d.source = "quick";
        Location l = p.getLocation();
        finish(p, d, l.getWorld() != null ? l.getWorld().getName() : "", l.getX(), l.getY(), l.getZ());
        return true;
    }

    private void finish(Player p, Store.Draft d, String world, double x, double y, double z) {
        try {
            String id = store.save(d, p.getName(), p.getUniqueId().toString(), world, x, y, z);
            say(p, ChatColor.GREEN + m("Спасибо! Репорт отправлен: ", "Thanks! Report sent: ") + ChatColor.GRAY + typeName(d.type) + " · " + id);
            getLogger().info("Новый репорт " + id + " от " + p.getName() + " (" + d.type + ")");
        } catch (Exception e) {
            say(p, ChatColor.RED + m("Не удалось сохранить репорт: ", "Couldn't save the report: ") + e.getMessage());
        }
    }

    /** Служебные команды менеджера: pcmreport toast | reload */
    private boolean adminCommand(CommandSender sender, String[] args) {
        if (!(sender instanceof ConsoleCommandSender) && !sender.hasPermission("protocore.report.admin")) {
            return true;
        }
        settings.reloadIfChanged(settingsFile());
        if (args.length > 0 && args[0].equalsIgnoreCase("toast")) {
            remind();
        } else if (args.length > 0 && args[0].equalsIgnoreCase("reload")) {
            sender.sendMessage("ProtoCoreReport: settings reloaded");
        }
        return true;
    }

    // ===================================================================== меню

    private ItemStack item(Material mat, String name, String... lore) {
        ItemStack it = new ItemStack(mat);
        ItemMeta meta = it.getItemMeta();
        if (meta != null) {
            meta.setDisplayName(ChatColor.RESET + name);
            List<String> l = new ArrayList<>();
            for (String s : lore) {
                l.add(ChatColor.GRAY + s);
            }
            meta.setLore(l);
            it.setItemMeta(meta);
        }
        return it;
    }

    private void openType(Player p) {
        Menu menu = new Menu(Step.TYPE, 0);
        Inventory inv = Bukkit.createInventory(menu, 27, m("Репорт: что случилось?", "Report: what happened?"));
        menu.inv = inv;
        inv.setItem(11, item(Material.REDSTONE, ChatColor.RED + m("Баг", "Bug"), m("Что-то работает не так,", "Something works wrong,"), m("краш, ошибка, дюп", "crash, error, dupe")));
        inv.setItem(13, item(Material.WRITABLE_BOOK, ChatColor.YELLOW + m("Отзыв на механику", "Feedback on a mechanic"), m("Что понравилось или мешает", "What you like or what's annoying")));
        inv.setItem(15, item(Material.GLOWSTONE_DUST, ChatColor.AQUA + m("Идея для улучшения", "Improvement idea"), m("Что добавить или изменить", "What to add or change")));
        inv.setItem(26, item(Material.BARRIER, ChatColor.GRAY + m("Отмена", "Cancel")));
        p.openInventory(inv);
    }

    private void openTarget(Player p, int page) {
        List<Settings.Target> all = settings.targets;
        int per = 45;
        int pages = Math.max(1, (all.size() + per - 1) / per);
        page = Math.max(0, Math.min(page, pages - 1));
        Menu menu = new Menu(Step.TARGET, page);
        String title = m("К чему относится?", "What is it about?") + (pages > 1 ? " " + (page + 1) + "/" + pages : "");
        Inventory inv = Bukkit.createInventory(menu, 54, title);
        menu.inv = inv;
        for (int i = 0; i < per && page * per + i < all.size(); i++) {
            Settings.Target t = all.get(page * per + i);
            boolean plugin = "plugin".equals(t.kind);
            inv.setItem(i, item(plugin ? Material.MAP : Material.PAPER, ChatColor.WHITE + t.name, plugin ? m("Плагин", "Plugin") : m("Мод", "Mod")));
        }
        if (page > 0) {
            inv.setItem(45, item(Material.ARROW, m("Назад", "Previous")));
        }
        inv.setItem(48, item(Material.GRASS_BLOCK, ChatColor.GREEN + m("Не знаю / сам Minecraft", "Not sure / Minecraft itself")));
        inv.setItem(49, item(Material.BARRIER, ChatColor.GRAY + m("Отмена", "Cancel")));
        if (page < pages - 1) {
            inv.setItem(53, item(Material.ARROW, m("Дальше", "Next")));
        }
        p.openInventory(inv);
    }

    @EventHandler(priority = EventPriority.HIGHEST)
    public void onClick(InventoryClickEvent e) {
        if (!(e.getInventory().getHolder() instanceof Menu)) {
            return;
        }
        e.setCancelled(true);
        // без InventoryView: в 1.21 он стал интерфейсом, и вызов ломает совместимость между версиями
        if (!(e.getWhoClicked() instanceof Player) || e.getRawSlot() < 0 || e.getRawSlot() >= e.getInventory().getSize()) {
            return;
        }
        Player p = (Player) e.getWhoClicked();
        Menu menu = (Menu) e.getInventory().getHolder();
        Session s = sessions.get(p.getUniqueId());
        int slot = e.getRawSlot();
        if (s == null) {
            p.closeInventory();
            return;
        }
        if (menu.step == Step.TYPE) {
            String type = slot == 11 ? "bug" : slot == 13 ? "feedback" : slot == 15 ? "idea" : null;
            if (slot == 26) {
                cancel(p);
                return;
            }
            if (type == null) {
                return;
            }
            s.draft.type = type;
            if (settings.targets.isEmpty()) {
                askText(p, s);
            } else {
                s.step = Step.TARGET;
                Bukkit.getScheduler().runTask(this, () -> openTarget(p, 0));
            }
        } else if (menu.step == Step.TARGET) {
            if (slot == 49) {
                cancel(p);
            } else if (slot == 45 && menu.page > 0) {
                Bukkit.getScheduler().runTask(this, () -> openTarget(p, menu.page - 1));
            } else if (slot == 53) {
                Bukkit.getScheduler().runTask(this, () -> openTarget(p, menu.page + 1));
            } else if (slot == 48) {
                s.draft.target = "minecraft";
                s.draft.targetName = "Minecraft";
                askText(p, s);
            } else if (slot >= 0 && slot < 45) {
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

    @EventHandler(priority = EventPriority.HIGHEST)
    public void onDrag(InventoryDragEvent e) {
        if (e.getInventory().getHolder() instanceof Menu) {
            e.setCancelled(true);
        }
    }

    private void cancel(Player p) {
        sessions.remove(p.getUniqueId());
        Bukkit.getScheduler().runTask(this, p::closeInventory);
        say(p, ChatColor.GRAY + m("Репорт отменён", "Report cancelled"));
    }

    private void askText(Player p, Session s) {
        s.step = Step.TEXT;
        Bukkit.getScheduler().runTask(this, p::closeInventory);
        say(p, ChatColor.YELLOW + m("Опиши проблему одним сообщением в чат.", "Describe it in one chat message.")
                + ChatColor.GRAY + m(" Его увидит только администрация. «отмена» — отменить.", " Only staff will see it. Type 'cancel' to abort."));
    }

    // ===================================================================== чат

    @EventHandler(priority = EventPriority.LOWEST, ignoreCancelled = true)
    public void onChat(AsyncPlayerChatEvent e) {
        Player p = e.getPlayer();
        Session s = sessions.get(p.getUniqueId());
        if (s == null || (s.step != Step.TEXT && s.step != Step.IMAGE)) {
            return;
        }
        e.setCancelled(true);
        String msg = e.getMessage().trim();
        if (msg.equalsIgnoreCase("отмена") || msg.equalsIgnoreCase("cancel")) {
            sessions.remove(p.getUniqueId());
            say(p, ChatColor.GRAY + m("Репорт отменён", "Report cancelled"));
            return;
        }
        if (s.step == Step.TEXT) {
            if (msg.length() < 3) {
                say(p, m("Опиши чуть подробнее", "A bit more detail, please"));
                return;
            }
            s.draft.text = msg.length() > 2000 ? msg.substring(0, 2000) : msg;
            s.step = Step.IMAGE;
            say(p, ChatColor.YELLOW + m("Есть скриншот? Вставь ссылку на картинку (Discord, Imgur…)", "Got a screenshot? Paste an image link (Discord, Imgur…)")
                    + ChatColor.GRAY + m(" или напиши «-», чтобы отправить без него.", " or type '-' to send without one."));
            return;
        }
        if (!msg.equals("-") && !msg.equalsIgnoreCase("нет") && !msg.equalsIgnoreCase("no")) {
            if (!Store.validUrl(msg)) {
                say(p, ChatColor.RED + m("Это не похоже на ссылку. Вставь ссылку https://… или «-»", "That's not a link. Paste https://… or '-'"));
                return;
            }
            s.draft.imageUrl = msg.trim();
        }
        sessions.remove(p.getUniqueId());
        finish(p, s.draft, s.world, s.x, s.y, s.z);
    }

    @EventHandler
    public void onQuit(PlayerQuitEvent e) {
        sessions.remove(e.getPlayer().getUniqueId());
    }

    // ===================================================================== напоминание

    /** Показать напоминание всем, кому положено, не чаще кулдауна. */
    private void remind() {
        if (!settings.reminder) {
            return;
        }
        long now = System.currentTimeMillis();
        if (now - lastToast < settings.cooldownSec * 1000L) {
            return;
        }
        lastToast = now;
        String text = settings.reminderText.isEmpty() ? m("Ошибка? Сообщи: /report", "Error? Report it: /report") : settings.reminderText;
        Bukkit.getScheduler().runTask(this, () -> {
            List<Player> targets = new ArrayList<>();
            for (Player p : Bukkit.getOnlinePlayers()) {
                if (shouldRemind(p)) {
                    targets.add(p);
                }
            }
            if (targets.isEmpty()) {
                return;
            }
            Advancement adv = hintAdvancement(text);
            for (Player p : targets) {
                p.spigot().sendMessage(ChatMessageType.ACTION_BAR, new TextComponent(ChatColor.LIGHT_PURPLE + text));
                if (adv != null) {
                    try {
                        AdvancementProgress pr = p.getAdvancementProgress(adv);
                        for (String c : pr.getRemainingCriteria()) {
                            pr.awardCriteria(c);
                        }
                    } catch (Exception ignored) {
                        // тост не получился — остаётся надпись над хотбаром
                    }
                }
            }
            if (adv != null) {
                // сразу забираем обратно, чтобы тост мог показаться снова
                Bukkit.getScheduler().runTaskLater(this, () -> {
                    for (Player p : targets) {
                        try {
                            AdvancementProgress pr = p.getAdvancementProgress(adv);
                            for (String c : pr.getAwardedCriteria()) {
                                pr.revokeCriteria(c);
                            }
                        } catch (Exception ignored) {
                            // игрок мог уже выйти
                        }
                    }
                }, 20L);
            }
        });
    }

    /**
     * Тост справа сверху — это скрытое «достижение» внутри ветки Minecraft. Оно не видно в меню
     * достижений и не пишется в чат; выдаётся и сразу забирается.
     */
    @SuppressWarnings("deprecation")
    private Advancement hintAdvancement(String text) {
        if (hint != null && text.equals(hintText)) {
            return hint;
        }
        removeHint();
        NamespacedKey key = new NamespacedKey(this, "report_hint");
        String safe = text.replace("\\", "\\\\").replace("\"", "\\\"");
        // 1.20.5+ — "id", раньше — "item"
        for (String iconKey : new String[]{"id", "item"}) {
            String json = "{\"parent\":\"minecraft:story/root\",\"criteria\":{\"t\":{\"trigger\":\"minecraft:impossible\"}},"
                    + "\"display\":{\"icon\":{\"" + iconKey + "\":\"minecraft:writable_book\"},\"title\":{\"text\":\"" + safe + "\"},"
                    + "\"description\":{\"text\":\"/report\"},\"frame\":\"task\",\"show_toast\":true,\"announce_to_chat\":false,\"hidden\":true}}";
            try {
                hint = Bukkit.getUnsafe().loadAdvancement(key, json);
                if (hint != null) {
                    hintText = text;
                    return hint;
                }
            } catch (Throwable ignored) {
                // пробуем другой формат
            }
        }
        return null;
    }

    @SuppressWarnings("deprecation")
    private void removeHint() {
        if (hint == null) {
            return;
        }
        try {
            Bukkit.getUnsafe().removeAdvancement(hint.getKey());
        } catch (Throwable ignored) {
            // не страшно
        }
        hint = null;
        hintText = "";
    }

    // ===================================================================== /report mute

    private File mutedFile() {
        return new File(getDataFolder(), "muted.txt");
    }

    private void loadMuted() {
        try {
            if (mutedFile().isFile()) {
                for (String l : Files.readAllLines(mutedFile().toPath(), StandardCharsets.UTF_8)) {
                    try {
                        muted.add(UUID.fromString(l.trim()));
                    } catch (IllegalArgumentException ignored) {
                        // пропускаем мусор
                    }
                }
            }
        } catch (Exception ignored) {
            // нет файла — нет заглушённых
        }
    }

    private void saveMuted() {
        try {
            //noinspection ResultOfMethodCallIgnored
            getDataFolder().mkdirs();
            Set<String> lines = new HashSet<>();
            for (UUID u : muted) {
                lines.add(u.toString());
            }
            Files.write(mutedFile().toPath(), lines, StandardCharsets.UTF_8);
        } catch (Exception e) {
            getLogger().warning("muted.txt: " + e.getMessage());
        }
    }
}
