package net.protocore.report.core;

import java.util.ArrayList;
import java.util.List;

/**
 * Описание интерфейса без классов Minecraft: цвета, текст, кнопки, меню.
 * Каждая сборка (загрузчик + версия) переводит это в объекты своей версии игры.
 */
public final class Ui {
    private Ui() {
    }

    /** Имена совпадают с ChatFormatting — сборка делает ChatFormatting.valueOf(name()). */
    public enum Color { RED, YELLOW, AQUA, GRAY, GREEN, WHITE, LIGHT_PURPLE, DARK_PURPLE, GOLD }

    /** Иконки кнопок — обычные предметы, есть во всех версиях с 1.13. */
    public enum Icon { REDSTONE, WRITABLE_BOOK, GLOWSTONE_DUST, BARRIER, MAP, PAPER, ARROW, GRASS_BLOCK }

    /** Строка из цветных кусков. */
    public static final class Text {
        public final List<String> parts = new ArrayList<>();
        public final List<Color> colors = new ArrayList<>();

        public Text add(String s, Color c) {
            parts.add(s);
            colors.add(c);
            return this;
        }

        public String plain() {
            StringBuilder b = new StringBuilder();
            for (String p : parts) {
                b.append(p);
            }
            return b.toString();
        }
    }

    public static final class Button {
        public final Icon icon;
        public final String name;
        public final Color color;
        public final String[] lore;

        public Button(Icon icon, String name, Color color, String... lore) {
            this.icon = icon;
            this.name = name;
            this.color = color;
            this.lore = lore;
        }
    }

    /** Окно-сундук на 3 или 6 рядов, в котором предметы — кнопки. */
    public static final class Menu {
        public final String title;
        public final int rows;
        public final Button[] slots;
        final Core.Step step;
        final int page;

        Menu(String title, int rows, Core.Step step, int page) {
            this.title = title;
            this.rows = rows;
            this.slots = new Button[rows * 9];
            this.step = step;
            this.page = page;
        }
    }
}
