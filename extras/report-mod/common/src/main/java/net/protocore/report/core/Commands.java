package net.protocore.report.core;

import com.mojang.brigadier.CommandDispatcher;
import com.mojang.brigadier.arguments.StringArgumentType;
import com.mojang.brigadier.builder.LiteralArgumentBuilder;
import com.mojang.brigadier.builder.RequiredArgumentBuilder;
import com.mojang.brigadier.exceptions.CommandSyntaxException;

import java.util.function.Predicate;

/**
 * Команды /report, /repo и служебная /pcmreport. Brigadier одинаков во всех версиях
 * с 1.13, поэтому дерево команд строится здесь, а сборка даёт только «кто вызвал».
 */
public final class Commands {
    private Commands() {
    }

    /** Достаёт игрока из источника команды (бросает ошибку, если вызвала консоль). */
    public interface PlayerOf<S> {
        Platform.Player get(S source) throws CommandSyntaxException;
    }

    /** Тело команды; ошибки (в т.ч. LinkageError на непредусмотренной версии игры) не роняют сервер. */
    private interface Body {
        void run() throws CommandSyntaxException;
    }

    private static int safe(Core core, int ok, Body b) throws CommandSyntaxException {
        try {
            b.run();
            return ok;
        } catch (CommandSyntaxException e) {
            throw e;
        } catch (Throwable t) {
            core.warn(t);
            return 0;
        }
    }

    public static <S> void register(CommandDispatcher<S> d, final Core core, final PlayerOf<S> player, Predicate<S> admin) {
        d.register(LiteralArgumentBuilder.<S>literal("report")
                .executes(c -> safe(core, 1, () -> core.report(player.get(c.getSource()))))
                .then(LiteralArgumentBuilder.<S>literal("mute").executes(c -> safe(core, 1, () -> core.mute(player.get(c.getSource()), true))))
                .then(LiteralArgumentBuilder.<S>literal("unmute").executes(c -> safe(core, 1, () -> core.mute(player.get(c.getSource()), false)))));
        d.register(LiteralArgumentBuilder.<S>literal("repo")
                .executes(c -> safe(core, 0, () -> core.repoUsage(player.get(c.getSource()))))
                .then(RequiredArgumentBuilder.<S, String>argument("args", StringArgumentType.greedyString())
                        .suggests((c, b) -> {
                            for (String s : core.repoSuggestions(b.getRemaining())) {
                                b.suggest(s);
                            }
                            return b.buildFuture();
                        })
                        .executes(c -> safe(core, 1, () -> core.repo(player.get(c.getSource()), StringArgumentType.getString(c, "args"))))));
        d.register(LiteralArgumentBuilder.<S>literal("pcmreport")
                .requires(admin)
                .then(LiteralArgumentBuilder.<S>literal("toast").executes(c -> safe(core, 1, () -> core.remind())))
                .then(LiteralArgumentBuilder.<S>literal("check").executes(c -> safe(core, 1, () -> core.check())))
                .then(LiteralArgumentBuilder.<S>literal("reload").executes(c -> safe(core, 1, () -> core.reload()))));
    }
}
