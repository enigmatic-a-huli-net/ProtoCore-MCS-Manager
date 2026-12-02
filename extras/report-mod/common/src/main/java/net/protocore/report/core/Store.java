package net.protocore.report.core;

import com.google.gson.GsonBuilder;
import com.google.gson.JsonObject;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;
import java.text.SimpleDateFormat;
import java.util.Date;
import java.util.Locale;
import java.util.TimeZone;
import java.util.concurrent.ThreadLocalRandom;

/**
 * Запись репорта: reports/&lt;id&gt;/report.json. Формат общий для плагина, мода и менеджера.
 */
public final class Store {
    public static final class Draft {
        public String type = "bug"; // bug | feedback | idea
        public String target = "";
        public String targetName = "";
        public String text = "";
        public String imageUrl = "";
        public String source = "menu";
    }

    private final File dir;

    public Store(File reportsDir) {
        this.dir = reportsDir;
    }

    /** Ссылка на картинку: только http(s), без пробелов, не длиннее 500 символов. */
    public static boolean validUrl(String s) {
        String t = s.trim();
        return t.length() <= 500 && (t.startsWith("https://") || t.startsWith("http://")) && !t.contains(" ") && t.length() > 10;
    }

    public static String normType(String s) {
        String t = s.toLowerCase(Locale.ROOT);
        if (t.startsWith("b") || t.startsWith("баг") || t.equals("б") || t.startsWith("ош")) {
            return "bug";
        }
        if (t.startsWith("f") || t.startsWith("от") || t.equals("о") || t.startsWith("мех")) {
            return "feedback";
        }
        if (t.startsWith("i") || t.startsWith("ид") || t.equals("и") || t.startsWith("пред")) {
            return "idea";
        }
        return null;
    }

    public String save(Draft d, String player, String uuid, String world, double x, double y, double z) throws IOException {
        SimpleDateFormat id = new SimpleDateFormat("yyyyMMdd-HHmmss", Locale.ROOT);
        SimpleDateFormat iso = new SimpleDateFormat("yyyy-MM-dd'T'HH:mm:ss'Z'", Locale.ROOT);
        iso.setTimeZone(TimeZone.getTimeZone("UTC"));
        Date now = new Date();
        String rid = id.format(now) + "-" + Integer.toHexString(ThreadLocalRandom.current().nextInt(0x1000, 0xffff));
        File rd = new File(dir, rid);
        if (!rd.mkdirs() && !rd.isDirectory()) {
            throw new IOException("не удалось создать " + rd);
        }
        JsonObject o = new JsonObject();
        o.addProperty("id", rid);
        o.addProperty("time", iso.format(now));
        o.addProperty("player", player);
        o.addProperty("uuid", uuid);
        o.addProperty("type", d.type);
        o.addProperty("target", d.target);
        o.addProperty("target_name", d.targetName);
        o.addProperty("text", d.text);
        o.addProperty("image_url", d.imageUrl);
        o.addProperty("world", world);
        o.addProperty("x", Math.round(x));
        o.addProperty("y", Math.round(y));
        o.addProperty("z", Math.round(z));
        o.addProperty("source", d.source);
        o.addProperty("status", "new");
        File tmp = new File(rd, "report.json.tmp");
        Files.write(tmp.toPath(), new GsonBuilder().setPrettyPrinting().create().toJson(o).getBytes(StandardCharsets.UTF_8));
        Files.move(tmp.toPath(), new File(rd, "report.json").toPath(), StandardCopyOption.REPLACE_EXISTING);
        return rid;
    }
}
