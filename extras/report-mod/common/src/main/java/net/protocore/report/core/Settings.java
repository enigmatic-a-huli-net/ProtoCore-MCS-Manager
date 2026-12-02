package net.protocore.report.core;

import com.google.gson.Gson;
import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Set;

/**
 * Настройки баг-трекера. Файл reports/settings.json пишет ProtoCore-MCS-Manager;
 * плагин перечитывает его, когда файл меняется, — перезапуск сервера не нужен.
 */
public final class Settings {
    /** Мод или плагин, к которому можно отнести репорт. */
    public static final class Target {
        public final String id;
        public final String name;
        public final String kind;

        Target(String id, String name, String kind) {
            this.id = id;
            this.name = name;
            this.kind = kind;
        }
    }

    public String reporters = "all"; // all | ops | list
    public Set<String> reporterList = new HashSet<>();
    public boolean reminder = true;
    public String reminderTo = "all"; // all | reporters | ops
    public int cooldownSec = 10;
    public String reminderText = "";
    public boolean quick = true;
    public String lang = "ru";
    public List<Target> targets = new ArrayList<>();

    private long loadedMtime = -1;

    /** Перечитать, если файл изменился. */
    public void reloadIfChanged(File file) {
        long m = file.isFile() ? file.lastModified() : 0;
        if (m == loadedMtime) {
            return;
        }
        loadedMtime = m;
        if (m == 0) {
            return;
        }
        try {
            String text = new String(Files.readAllBytes(file.toPath()), StandardCharsets.UTF_8);
            JsonObject o = new Gson().fromJson(text, JsonObject.class);
            if (o == null) {
                return;
            }
            reporters = str(o, "reporters", "all");
            reporterList = new HashSet<>();
            if (o.has("reporter_list") && o.get("reporter_list").isJsonArray()) {
                for (JsonElement e : o.getAsJsonArray("reporter_list")) {
                    reporterList.add(e.getAsString().toLowerCase(Locale.ROOT));
                }
            }
            reminder = !o.has("reminder") || o.get("reminder").getAsBoolean();
            reminderTo = str(o, "reminder_to", "all");
            // кулдаун: от 3 секунд до 2 минут — больше нельзя
            int cd = o.has("cooldown_sec") ? o.get("cooldown_sec").getAsInt() : 10;
            cooldownSec = Math.max(3, Math.min(120, cd));
            reminderText = str(o, "reminder_text", "");
            quick = !o.has("quick") || o.get("quick").getAsBoolean();
            lang = str(o, "lang", "ru");
            targets = new ArrayList<>();
            if (o.has("targets") && o.get("targets").isJsonArray()) {
                JsonArray a = o.getAsJsonArray("targets");
                for (JsonElement e : a) {
                    JsonObject t = e.getAsJsonObject();
                    targets.add(new Target(str(t, "id", ""), str(t, "name", ""), str(t, "kind", "mod")));
                }
            }
        } catch (Exception ex) {
            // испорченный файл — оставляем прежние настройки
        }
    }

    private static String str(JsonObject o, String k, String def) {
        return o.has(k) && !o.get(k).isJsonNull() ? o.get(k).getAsString() : def;
    }

    public boolean en() {
        return "en".equals(lang);
    }
}
