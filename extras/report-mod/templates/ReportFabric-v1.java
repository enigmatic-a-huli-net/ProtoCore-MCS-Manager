package net.protocore.report;

import net.fabricmc.api.DedicatedServerModInitializer;
import net.fabricmc.fabric.api.command.v1.CommandRegistrationCallback;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerLifecycleEvents;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerTickEvents;
import net.fabricmc.fabric.api.networking.v1.ServerPlayConnectionEvents;
import net.minecraft.server.level.ServerPlayer;
import net.protocore.report.core.Commands;
import net.protocore.report.mc.Mc;

/** Баг-трекер ProtoCore — Fabric 1.16–1.18 (чат перехватывает ChatMixin). */
public final class ReportFabric implements DedicatedServerModInitializer {
    static final Mc MC = new Mc();

    @Override
    public void onInitializeServer() {
        ServerLifecycleEvents.SERVER_STARTED.register(MC::started);
        ServerTickEvents.END_SERVER_TICK.register(s -> MC.tick());
        ServerPlayConnectionEvents.DISCONNECT.register((h, s) -> MC.core.logout(h.player.getUUID()));
        CommandRegistrationCallback.EVENT.register((d, dedicated) -> Commands.register(d, MC.core, MC::player, Mc::admin));
    }

    /** Из ChatMixin: true — сообщение забрал баг-трекер. */
    public static boolean chat(ServerPlayer p, String text) {
        return MC.core.chat(MC.player(p), text);
    }
}
