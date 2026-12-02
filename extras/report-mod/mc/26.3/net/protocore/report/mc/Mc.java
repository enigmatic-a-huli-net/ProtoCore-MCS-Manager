package net.protocore.report.mc;

import net.minecraft.ChatFormatting;
import net.minecraft.advancements.Advancement;
import net.minecraft.advancements.AdvancementHolder;
import net.minecraft.advancements.AdvancementProgress;
import net.minecraft.advancements.AdvancementRequirements;
import net.minecraft.advancements.AdvancementRewards;
import net.minecraft.advancements.AdvancementType;
import net.minecraft.advancements.triggers.CriteriaTriggers;
import net.minecraft.advancements.triggers.Criterion;
import net.minecraft.advancements.DisplayInfo;
import net.minecraft.advancements.triggers.ImpossibleTrigger;
import net.minecraft.commands.CommandSourceStack;
import net.minecraft.core.component.DataComponents;
import net.minecraft.network.chat.Component;
import net.minecraft.network.chat.MutableComponent;
import net.minecraft.network.protocol.game.ClientboundUpdateAdvancementsPacket;
import net.minecraft.resources.Identifier;
import net.minecraft.server.MinecraftServer;
import net.minecraft.server.level.ServerPlayer;
import net.minecraft.world.Container;
import net.minecraft.world.SimpleContainer;
import net.minecraft.world.SimpleMenuProvider;
import net.minecraft.world.entity.player.Inventory;
import net.minecraft.world.inventory.ChestMenu;
import net.minecraft.world.inventory.ContainerInput;
import net.minecraft.world.inventory.MenuType;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;
import net.minecraft.world.item.component.ItemLore;
import net.protocore.report.core.Core;
import net.protocore.report.core.Platform;
import net.protocore.report.core.Ui;

import java.io.File;
import java.util.ArrayList;
import java.util.Collection;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.Set;
import java.util.UUID;

/** Minecraft 26.3+ (общий код для NeoForge и Fabric). */
public final class Mc implements Platform {
    private static final Identifier HINT_ID = Identifier.fromNamespaceAndPath("protocore_report", "hint");

    public final Core core = new Core();
    private MinecraftServer server;
    /** Тосты, которые надо убрать через пару секунд (тик → игроки). */
    private final List<Object[]> hide = new ArrayList<>();
    private long tick;

    public void started(MinecraftServer s) {
        server = s;
        core.start(this);
    }

    public void tick() {
        tick++;
        core.tick();
        if (!hide.isEmpty()) {
            hide.removeIf(h -> {
                if ((long) h[0] > tick) {
                    return false;
                }
                ClientboundUpdateAdvancementsPacket pk = new ClientboundUpdateAdvancementsPacket(false, List.of(), Set.of(HINT_ID), Map.of(), false);
                for (Object o : (List<?>) h[1]) {
                    ServerPlayer p = (ServerPlayer) o;
                    if (!p.hasDisconnected()) {
                        p.connection.send(pk);
                    }
                }
                return true;
            });
        }
    }

    public Platform.Player player(ServerPlayer p) {
        return new P(p);
    }

    public Platform.Player player(CommandSourceStack s) throws com.mojang.brigadier.exceptions.CommandSyntaxException {
        return new P(s.getPlayerOrException());
    }

    /** Текст сообщения игрока (Fabric: событие ALLOW_CHAT_MESSAGE). */
    public static String chatText(net.minecraft.network.chat.PlayerChatMessage m) {
        return m.signedContent();
    }

    public static boolean admin(CommandSourceStack s) {
        return s.permissions().hasPermission(net.minecraft.server.permissions.Permissions.COMMANDS_OWNER);
    }

    // ===================================================================== Platform

    @Override
    public File serverDir() {
        return server.getServerDirectory().toFile();
    }

    @Override
    public Collection<? extends Platform.Player> players() {
        List<P> out = new ArrayList<>();
        for (ServerPlayer p : server.getPlayerList().getPlayers()) {
            out.add(new P(p));
        }
        return out;
    }

    @Override
    public void toast(Collection<? extends Platform.Player> to, String title, String description) {
        Criterion<?> crit = CriteriaTriggers.IMPOSSIBLE.createCriterion(new ImpossibleTrigger.TriggerInstance());
        AdvancementRequirements req = AdvancementRequirements.allOf(List.of("t"));
        DisplayInfo display = new DisplayInfo(new net.minecraft.world.item.ItemStackTemplate(Items.WRITABLE_BOOK), Component.literal(title), Component.literal(description),
                Optional.empty(), AdvancementType.TASK, true, false, true);
        Advancement adv = new Advancement(Optional.of(Identifier.withDefaultNamespace("story/root")), Optional.of(display), AdvancementRewards.EMPTY, Map.of("t", crit), req, false, Optional.empty());
        AdvancementProgress progress = new AdvancementProgress();
        progress.update(req);
        progress.grantProgress("t");
        ClientboundUpdateAdvancementsPacket show = new ClientboundUpdateAdvancementsPacket(false, List.of(new ClientboundUpdateAdvancementsPacket.PositionedAdvancement(new AdvancementHolder(HINT_ID, adv), 0f, 0f)), Set.of(), Map.of(HINT_ID, progress), true);
        List<ServerPlayer> sent = new ArrayList<>();
        for (Platform.Player x : to) {
            ServerPlayer p = ((P) x).p;
            p.connection.send(show);
            sent.add(p);
        }
        hide.add(new Object[]{tick + 40, sent});
    }

    @Override
    public void check() {
        for (Ui.Icon i : Ui.Icon.values()) {
            button(new Ui.Button(i, "x", Ui.Color.RED, "y"));
        }
        text(new Ui.Text().add("x", Ui.Color.RED));
        toast(java.util.Collections.<P>emptyList(), "t", "d");
    }

    // ===================================================================== игрок

    private final class P implements Platform.Player {
        final ServerPlayer p;

        P(ServerPlayer p) {
            this.p = p;
        }

        @Override
        public UUID uuid() {
            return p.getUUID();
        }

        @Override
        public String name() {
            return p.getName().getString();
        }

        @Override
        public boolean op() {
            return p.permissions().hasPermission(net.minecraft.server.permissions.Permissions.COMMANDS_GAMEMASTER);
        }

        @Override
        public String world() {
            return p.level().dimension().identifier().toString();
        }

        @Override
        public double x() {
            return p.getX();
        }

        @Override
        public double y() {
            return p.getY();
        }

        @Override
        public double z() {
            return p.getZ();
        }

        @Override
        public void send(Ui.Text t) {
            p.sendSystemMessage(text(t));
        }

        @Override
        public void open(Ui.Menu m) {
            SimpleContainer c = new SimpleContainer(m.rows * 9);
            for (int i = 0; i < m.slots.length; i++) {
                if (m.slots[i] != null) {
                    c.setItem(i, button(m.slots[i]));
                }
            }
            MenuType<?> type = m.rows == 6 ? MenuType.GENERIC_9x6 : MenuType.GENERIC_9x3;
            p.openMenu(new SimpleMenuProvider((id, inv, pl) -> new Chest(type, id, inv, c, m.rows, this, m), Component.literal(m.title)));
        }

        @Override
        public void close() {
            p.closeContainer();
        }
    }

    /** Окно-сундук: предметы — кнопки, забрать их нельзя. */
    private final class Chest extends ChestMenu {
        final P owner;
        final Ui.Menu menu;

        Chest(MenuType<?> type, int id, Inventory inv, Container c, int rows, P owner, Ui.Menu menu) {
            super(type, id, inv, c, rows);
            this.owner = owner;
            this.menu = menu;
        }

        @Override
        public void clicked(int slot, int button, ContainerInput clickType, net.minecraft.world.entity.player.Player player) {
            setCarried(ItemStack.EMPTY);
            sendAllDataToRemote();
            core.click(owner, menu, slot);
        }

        @Override
        public ItemStack quickMoveStack(net.minecraft.world.entity.player.Player player, int index) {
            return ItemStack.EMPTY;
        }

        @Override
        public boolean stillValid(net.minecraft.world.entity.player.Player player) {
            return true;
        }
    }

    // ===================================================================== текст и предметы

    static MutableComponent text(Ui.Text t) {
        MutableComponent out = Component.empty();
        for (int i = 0; i < t.parts.size(); i++) {
            out.append(Component.literal(t.parts.get(i)).withStyle(ChatFormatting.valueOf(t.colors.get(i).name())));
        }
        return out;
    }

    static Item icon(Ui.Icon i) {
        switch (i) {
            case REDSTONE: return Items.REDSTONE;
            case WRITABLE_BOOK: return Items.WRITABLE_BOOK;
            case GLOWSTONE_DUST: return Items.GLOWSTONE_DUST;
            case BARRIER: return Items.BARRIER;
            case MAP: return Items.MAP;
            case ARROW: return Items.ARROW;
            case GRASS_BLOCK: return Items.GRASS_BLOCK;
            default: return Items.PAPER;
        }
    }

    static ItemStack button(Ui.Button b) {
        ItemStack s = new ItemStack(icon(b.icon));
        ChatFormatting color = ChatFormatting.valueOf(b.color.name());
        s.set(DataComponents.CUSTOM_NAME, Component.literal(b.name).withStyle(st -> st.withItalic(false).withColor(color)));
        List<Component> l = new ArrayList<>();
        for (String x : b.lore) {
            l.add(Component.literal(x).withStyle(st -> st.withItalic(false).withColor(ChatFormatting.GRAY)));
        }
        if (!l.isEmpty()) {
            s.set(DataComponents.LORE, new ItemLore(l));
        }
        return s;
    }
}
