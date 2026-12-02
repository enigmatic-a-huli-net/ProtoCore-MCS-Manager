package net.protocore.report.core;

import net.protocore.report.core.Ui.Button;
import net.protocore.report.core.Ui.Color;
import net.protocore.report.core.Ui.Icon;
import net.protocore.report.core.Ui.Menu;
import net.protocore.report.core.Ui.Text;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.UUID;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ConcurrentLinkedQueue;

/**
 * Вся логика баг-трекера без классов Minecraft. Сборки под разные загрузчики и
 * версии только переводят события игры в вызовы этого класса.
 */
public final class Core {

    enum Step { TYPE, TARGET, TEXT, IMAGE }

    private static final class Session {
        final Store.Draft draft = new Store.Draft();
        Step step = Step.TYPE;
        Menu menu;
        String world = "";
        double x, y, z;
        final long started = System.currentTimeMillis();
    }

    private final Settings settings = new Settings();
    private final Map<UUID, Session> sessions = new ConcurrentHashMap<>();
    private final Set<UUID> muted = Collections.newSetFromMap(new ConcurrentHashMap<UUID, Boolean>());
    /** Действия на следующий тик сервера: из клика по окну нельзя сразу открыть другое. */
    private final ConcurrentLinkedQueue<Runnable> later = new ConcurrentLinkedQueue<>();
    private Platform platform;
    private File reportsDir;
    private Store store;
    private long lastToast = 0;
    private long tick = 0;

    // ===================================================================== жизненный цикл

    public void start(Platform p) {
        platform = p;
        reportsDir = new File(p.serverDir().getAbsoluteFile(), "reports");
        //noinspection ResultOfMethodCallIgnored
        reportsDir.mkdirs();
        store = new Store(reportsDir);
        loadMuted();
        settings.reloadIfChanged(settingsFile());
        // эту строку ищет менеджер: значит, мод загрузился и /report работает
        System.out.println("[ProtoCore Report] ready");
    }

    public void tick() {
        tick++;
        Runnable r;
        while ((r = later.poll()) != null) {
            try {
                r.run();
            } catch (Throwable t) {
                // ошибка в одном действии (в т.ч. несовместимость с версией игры) не должна ронять сервер
                warn(t);
            }
        }
        if (tick % 100 == 0 && reportsDir != null) {
            settings.reloadIfChanged(settingsFile());
            long now = System.currentTimeMillis();
            sessions.values().removeIf(s -> now - s.started > 600_000L);
        }
    }

    /** Сообщить в лог сервера о сбое, не роняя его (печатается один раз на вид ошибки). */
    private final Set<String> warned = Collections.newSetFromMap(new ConcurrentHashMap<String, Boolean>());

    void warn(Throwable t) {
        if (warned.add(String.valueOf(t))) {
            System.err.println("[ProtoCore Report] " + t);
        }
    }

    public void logout(UUID id) {
        sessions.remove(id);
    }

    private File settingsFile() {
        return new File(reportsDir, "settings.json");
    }

    // ===================================================================== тексты и права

    String m(String ru, String en) {
        return settings.en() ? en : ru;
    }

    private static Text pre() {
        return new Text().add("[", Color.DARK_PURPLE).add("Report", Color.LIGHT_PURPLE).add("] ", Color.DARK_PURPLE);
    }

    private static void say(Platform.Player p, String text, Color c) {
        p.send(pre().add(text, c));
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

    private boolean canReport(Platform.Player p) {
        switch (settings.reporters) {
            case "ops":
                return p.op();
            case "list":
                return p.op() || settings.reporterList.contains(p.name().toLowerCase(Locale.ROOT));
            default:
                return true;
        }
    }

    private boolean shouldRemind(Platform.Player p) {
        if (muted.contains(p.uuid())) {
            return false;
        }
        switch (settings.reminderTo) {
            case "ops":
                return p.op();
            case "reporters":
                return canReport(p);
            default:
                return true;
        }
    }

    private boolean allowed(Platform.Player p) {
        if (reportsDir == null) {
            return false;
        }
        settings.reloadIfChanged(settingsFile());
        if (!canReport(p)) {
            say(p, m("Отправлять репорты на этом сервере можно не всем — попроси администратора.",
                    "Only some players can send reports here — ask an admin."), Color.RED);
            return false;
        }
        return true;
    }

    // ===================================================================== команды

    public void report(Platform.Player p) {
        if (!allowed(p)) {
            return;
        }
        Session s = new Session();
        s.world = p.world();
        s.x = p.x();
        s.y = p.y();
        s.z = p.z();
        sessions.put(p.uuid(), s);
        openType(p, s);
    }

    public void mute(Platform.Player p, boolean on) {
        if (on) {
            muted.add(p.uuid());
        } else {
            muted.remove(p.uuid());
        }
        saveMuted();
        say(p, on ? m("Напоминания об ошибках выключены. Включить: /report unmute", "Error reminders off. Turn on: /report unmute")
                : m("Напоминания об ошибках включены", "Error reminders on"), Color.GRAY);
    }

    public void repoUsage(Platform.Player p) {
        say(p, m("Использование: /repo <баг|отзыв|идея> <текст>", "Usage: /repo <bug|feedback|idea> <text>"), Color.YELLOW);
    }

    /** Подсказки для первого слова /repo. */
    public List<String> repoSuggestions(String typed) {
        List<String> out = new ArrayList<>();
        if (typed.contains(" ")) {
            return out;
        }
        String low = typed.toLowerCase(Locale.ROOT);
        for (String s : settings.en() ? new String[]{"bug", "feedback", "idea"} : new String[]{"баг", "отзыв", "идея"}) {
            if (s.startsWith(low)) {
                out.add(s);
            }
        }
        return out;
    }

    /** /repo <тип> <текст> — одной строкой (Brigadier word() не принимает кириллицу). */
    public void repo(Platform.Player p, String args) {
        if (!allowed(p)) {
            return;
        }
        if (!settings.quick) {
            say(p, m("Быстрые репорты выключены — используй /report", "Quick reports are off — use /report"), Color.GRAY);
            return;
        }
        String[] parts = args.trim().split("\\s+", 2);
        String type = Store.normType(parts[0]);
        String text = parts.length > 1 ? parts[1].trim() : "";
        if (type == null) {
            say(p, m("Тип: баг, отзыв или идея. Пример: /repo баг падает сервер у фермы",
                    "Type: bug, feedback or idea. Example: /repo bug server crashes at the farm"), Color.YELLOW);
            return;
        }
        if (text.length() < 3) {
            say(p, m("Опиши подробнее", "Please describe it in more detail"), Color.YELLOW);
            return;
        }
        Store.Draft d = new Store.Draft();
        d.type = type;
        d.text = cut(text);
        d.source = "quick";
        finish(p, d, p.world(), p.x(), p.y(), p.z());
    }

    /** pcmreport check — самопроверка (CI): пишет в лог «check ok» или ошибку. */
    public void check() {
        try {
            platform.check();
            System.out.println("[ProtoCore Report] check ok");
        } catch (Throwable t) {
            System.out.println("[ProtoCore Report] check FAILED: " + t);
        }
    }

    /** pcmreport reload — менеджер просит перечитать настройки. */
    public void reload() {
        if (reportsDir != null) {
            settings.reloadIfChanged(settingsFile());
        }
    }

    private static String cut(String s) {
        return s.length() > 2000 ? s.substring(0, 2000) : s;
    }

    private void finish(Platform.Player p, Store.Draft d, String world, double x, double y, double z) {
        try {
            String id = store.save(d, p.name(), p.uuid().toString(), world, x, y, z);
            p.send(pre().add(m("Спасибо! Репорт отправлен: ", "Thanks! Report sent: "), Color.GREEN)
                    .add(typeName(d.type) + " · " + id, Color.GRAY));
        } catch (Exception ex) {
            say(p, m("Не удалось сохранить репорт: ", "Couldn't save the report: ") + ex.getMessage(), Color.RED);
        }
    }

    // ===================================================================== меню

    private void show(Platform.Player p, Session s, Menu menu) {
        s.menu = menu;
        p.open(menu);
    }

    private void openType(Platform.Player p, Session s) {
        Menu c = new Menu(m("Репорт: что случилось?", "Report: what happened?"), 3, Step.TYPE, 0);
        c.slots[11] = new Button(Icon.REDSTONE, m("Баг", "Bug"), Color.RED, m("Что-то работает не так,", "Something works wrong,"), m("краш, ошибка, дюп", "crash, error, dupe"));
        c.slots[13] = new Button(Icon.WRITABLE_BOOK, m("Отзыв на механику", "Feedback on a mechanic"), Color.YELLOW, m("Что понравилось или мешает", "What you like or what's annoying"));
        c.slots[15] = new Button(Icon.GLOWSTONE_DUST, m("Идея для улучшения", "Improvement idea"), Color.AQUA, m("Что добавить или изменить", "What to add or change"));
        c.slots[26] = new Button(Icon.BARRIER, m("Отмена", "Cancel"), Color.GRAY);
        show(p, s, c);
    }

    private void openTarget(Platform.Player p, Session s, int page) {
        List<Settings.Target> all = settings.targets;
        int per = 45;
        int pages = Math.max(1, (all.size() + per - 1) / per);
        int pg = Math.max(0, Math.min(page, pages - 1));
        String title = m("К чему относится?", "What is it about?") + (pages > 1 ? " " + (pg + 1) + "/" + pages : "");
        Menu c = new Menu(title, 6, Step.TARGET, pg);
        for (int i = 0; i < per && pg * per + i < all.size(); i++) {
            Settings.Target t = all.get(pg * per + i);
            boolean plugin = "plugin".equals(t.kind);
            c.slots[i] = new Button(plugin ? Icon.MAP : Icon.PAPER, t.name, Color.WHITE, plugin ? m("Плагин", "Plugin") : m("Мод", "Mod"));
        }
        if (pg > 0) {
            c.slots[45] = new Button(Icon.ARROW, m("Назад", "Previous"), Color.WHITE);
        }
        c.slots[48] = new Button(Icon.GRASS_BLOCK, m("Не знаю / сам Minecraft", "Not sure / Minecraft itself"), Color.GREEN);
        c.slots[49] = new Button(Icon.BARRIER, m("Отмена", "Cancel"), Color.GRAY);
        if (pg < pages - 1) {
            c.slots[53] = new Button(Icon.ARROW, m("Дальше", "Next"), Color.WHITE);
        }
        show(p, s, c);
    }

    /** Клик по слоту нашего меню. Вызывать можно из обработчика клика: действие выполнится на следующем тике. */
    public void click(final Platform.Player p, final Menu menu, final int slot) {
        if (slot < 0 || slot >= menu.slots.length) {
            return;
        }
        later.add(() -> onButton(p, menu, slot));
    }

    private void onButton(Platform.Player p, Menu menu, int slot) {
        Session s = sessions.get(p.uuid());
        if (s == null || s.menu != menu) {
            p.close();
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
                openTarget(p, s, 0);
            }
        } else if (menu.step == Step.TARGET) {
            if (slot == 49) {
                cancel(p);
            } else if (slot == 45 && menu.page > 0) {
                openTarget(p, s, menu.page - 1);
            } else if (slot == 53) {
                openTarget(p, s, menu.page + 1);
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

    private void cancel(Platform.Player p) {
        sessions.remove(p.uuid());
        p.close();
        say(p, m("Репорт отменён", "Report cancelled"), Color.GRAY);
    }

    private void askText(Platform.Player p, Session s) {
        s.step = Step.TEXT;
        s.menu = null;
        p.close();
        p.send(pre().add(m("Опиши проблему одним сообщением в чат.", "Describe it in one chat message."), Color.YELLOW)
                .add(m(" Его увидит только администрация. «отмена» — отменить.", " Only staff will see it. Type 'cancel' to abort."), Color.GRAY));
    }

    // ===================================================================== чат

    /** Сообщение игрока в чат. true — это ответ для репорта, в общий чат его не пускать. */
    public boolean chat(Platform.Player p, String raw) {
        Session s = sessions.get(p.uuid());
        if (s == null || (s.step != Step.TEXT && s.step != Step.IMAGE)) {
            return false;
        }
        final String msg = raw.trim();
        // на старых версиях команды тоже приходят «сообщением в чат» — их не трогаем
        if (msg.startsWith("/")) {
            return false;
        }
        // ответ обрабатываем в потоке сервера (чат на новых версиях приходит из сетевого потока)
        later.add(() -> answer(p, s, msg));
        return true;
    }

    private void answer(Platform.Player p, Session s, String msg) {
        if (sessions.get(p.uuid()) != s) {
            return;
        }
        if (msg.equalsIgnoreCase("отмена") || msg.equalsIgnoreCase("cancel")) {
            sessions.remove(p.uuid());
            say(p, m("Репорт отменён", "Report cancelled"), Color.GRAY);
            return;
        }
        if (s.step == Step.TEXT) {
            if (msg.length() < 3) {
                say(p, m("Опиши чуть подробнее", "A bit more detail, please"), Color.YELLOW);
                return;
            }
            s.draft.text = cut(msg);
            s.step = Step.IMAGE;
            p.send(pre().add(m("Есть скриншот? Вставь ссылку на картинку (Discord, Imgur…)", "Got a screenshot? Paste an image link (Discord, Imgur…)"), Color.YELLOW)
                    .add(m(" или напиши «-», чтобы отправить без него.", " or type '-' to send without one."), Color.GRAY));
            return;
        }
        if (!msg.equals("-") && !msg.equalsIgnoreCase("нет") && !msg.equalsIgnoreCase("no")) {
            if (!Store.validUrl(msg)) {
                say(p, m("Это не похоже на ссылку. Вставь ссылку https://… или «-»", "That's not a link. Paste https://… or '-'"), Color.RED);
                return;
            }
            s.draft.imageUrl = msg;
        }
        sessions.remove(p.uuid());
        finish(p, s.draft, s.world, s.x, s.y, s.z);
    }

    // ===================================================================== напоминание

    /** pcmreport toast — менеджер увидел ошибку в консоли. */
    public void remind() {
        if (platform == null) {
            return;
        }
        settings.reloadIfChanged(settingsFile());
        if (!settings.reminder) {
            return;
        }
        long now = System.currentTimeMillis();
        if (now - lastToast < settings.cooldownSec * 1000L) {
            return;
        }
        lastToast = now;
        String text = settings.reminderText.isEmpty() ? m("Ошибка? Сообщи: /report", "Error? Report it: /report") : settings.reminderText;
        List<Platform.Player> targets = new ArrayList<>();
        for (Platform.Player p : platform.players()) {
            if (shouldRemind(p)) {
                targets.add(p);
            }
        }
        if (!targets.isEmpty()) {
            try {
                platform.toast(targets, text, "/report");
            } catch (Throwable t) {
                warn(t);
            }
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
