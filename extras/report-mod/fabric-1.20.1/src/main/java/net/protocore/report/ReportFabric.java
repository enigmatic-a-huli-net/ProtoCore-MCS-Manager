package net.protocore.report;

import net.fabricmc.api.DedicatedServerModInitializer;
import net.fabricmc.fabric.api.command.v2.CommandRegistrationCallback;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerLifecycleEvents;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerTickEvents;
import net.fabricmc.fabric.api.message.v1.ServerMessageEvents;
import net.fabricmc.fabric.api.networking.v1.ServerPlayConnectionEvents;
import net.protocore.report.core.Commands;
import net.protocore.report.mc.Mc;

/** Баг-трекер ProtoCore — Fabric. Только сервер: игрокам ничего ставить не нужно. */
public final class ReportFabric implements DedicatedServerModInitializer {
    private final Mc mc = new Mc();

    @Override
    public void onInitializeServer() {
        ServerLifecycleEvents.SERVER_STARTED.register(mc::started);
        ServerTickEvents.END_SERVER_TICK.register(s -> mc.tick());
        ServerPlayConnectionEvents.DISCONNECT.register((h, s) -> mc.core.logout(h.getPlayer().getUUID()));
        CommandRegistrationCallback.EVENT.register((d, reg, env) -> Commands.register(d, mc.core, mc::player, Mc::admin));
        ServerMessageEvents.ALLOW_CHAT_MESSAGE.register((msg, sender, params) -> !mc.core.chat(mc.player(sender), Mc.chatText(msg)));
    }
}
