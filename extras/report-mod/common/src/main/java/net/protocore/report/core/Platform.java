package net.protocore.report.core;

import java.io.File;
import java.util.Collection;
import java.util.UUID;

/** То, что ядру нужно от конкретной сборки мода. */
public interface Platform {

    /** Игрок на сервере. */
    interface Player {
        UUID uuid();

        String name();

        /** Оператор (уровень прав 2+). */
        boolean op();

        String world();

        double x();

        double y();

        double z();

        void send(Ui.Text text);

        /** Открыть меню; клики по нему сборка передаёт в {@link Core#click}. */
        void open(Ui.Menu menu);

        void close();
    }

    /** Папка сервера (там лежит reports/). */
    File serverDir();

    Collection<? extends Player> players();

    /** Самопроверка для CI: собрать кнопки, текст и пакет тоста без игроков. */
    default void check() {
    }

    /** Всплывашка справа сверху (тост «достижения»), не попадает в чат и меню достижений. */
    void toast(Collection<? extends Player> to, String title, String description);
}
