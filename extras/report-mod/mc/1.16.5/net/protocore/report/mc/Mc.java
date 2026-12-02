package net.protocore.report.mc;

import net.minecraft.ChatFormatting;
import net.minecraft.advancements.Advancement;
import net.minecraft.advancements.AdvancementProgress;
import net.minecraft.advancements.AdvancementRewards;
import net.minecraft.advancements.Criterion;
import net.minecraft.advancements.DisplayInfo;
import net.minecraft.advancements.FrameType;
import net.minecraft.advancements.critereon.ImpossibleTrigger;
import net.minecraft.commands.CommandSourceStack;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.ListTag;
import net.minecraft.nbt.StringTag;
import net.minecraft.network.chat.Component;
import net.minecraft.network.chat.MutableComponent;
import net.minecraft.network.protocol.game.ClientboundUpdateAdvancementsPacket;
import net.minecraft.resources.ResourceLocation;
import net.minecraft.server.MinecraftServer;
import net.minecraft.server.level.ServerPlayer;
import net.minecraft.world.Container;
import net.minecraft.world.SimpleContainer;
import net.minecraft.world.SimpleMenuProvider;
import net.minecraft.world.entity.player.Inventory;
import net.minecraft.world.inventory.ChestMenu;
import net.minecraft.world.inventory.ClickType;
import net.minecraft.world.inventory.MenuType;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;
import net.protocore.report.core.Core;
import net.protocore.report.core.Platform;
import net.protocore.report.core.Ui;

import java.io.File;
import java.util.ArrayList;
import java.util.Collection;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.UUID;

/** Minecraft 1.16.5 (Java 8) (общий код для Forge и Fabric). */
public final class Mc implements Platform {
    private static final ResourceLocation HINT_ID = new ResourceLocation("protocore_report", "hint");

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
                ClientboundUpdateAdvancementsPacket pk = new ClientboundUpdateAdvancementsPacket(false, java.util.Collections.<Advancement>emptyList(), java.util.Collections.singleton(HINT_ID), java.util.Collections.<ResourceLocation, AdvancementProgress>emptyMap());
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

    public static boolean admin(CommandSourceStack s) {
        return s.hasPermission(4);
    }

    // ===================================================================== Platform

    @Override
    public File serverDir() {
        return server.getServerDirectory();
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
        Map<String, Criterion> crit = java.util.Collections.singletonMap("t", new Criterion(new ImpossibleTrigger.TriggerInstance()));
        String[][] req = {{"t"}};
        DisplayInfo display = new DisplayInfo(new ItemStack(Items.WRITABLE_BOOK), new net.minecraft.network.chat.TextComponent(title), new net.minecraft.network.chat.TextComponent(description),
                null, FrameType.TASK, true, false, true);
        Advancement parent = server.getAdvancements().getAdvancement(new ResourceLocation("story/root"));
        Advancement adv = new Advancement(HINT_ID, parent, display, AdvancementRewards.EMPTY, crit, req);
        AdvancementProgress progress = new AdvancementProgress();
        progress.update(crit, req);
        progress.grantProgress("t");
        ClientboundUpdateAdvancementsPacket show = new ClientboundUpdateAdvancementsPacket(false, java.util.Collections.singletonList(adv), java.util.Collections.<ResourceLocation>emptySet(), java.util.Collections.singletonMap(HINT_ID, progress));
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
            return p.hasPermissions(2);
        }

        @Override
        public String world() {
            return p.getLevel().dimension().location().toString();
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
            p.sendMessage(text(t), net.minecraft.Util.NIL_UUID);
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
            p.openMenu(new SimpleMenuProvider((id, inv, pl) -> new Chest(type, id, inv, c, m.rows, this, m), new net.minecraft.network.chat.TextComponent(m.title)));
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
        public ItemStack clicked(int slot, int button, ClickType clickType, net.minecraft.world.entity.player.Player player) {
            // 1.16: предмет «в руке» хранится в инвентаре игрока; возвращаем окну исходный вид
            player.inventory.setCarried(ItemStack.EMPTY);
            if (player instanceof ServerPlayer) {
                ServerPlayer sp = (ServerPlayer) player;
                sp.refreshContainer(this);
                sp.connection.send(new net.minecraft.network.protocol.game.ClientboundContainerSetSlotPacket(-1, -1, ItemStack.EMPTY));
            }
            core.click(owner, menu, slot);
            // в 1.16 клиент ждёт в ответ тот же предмет, иначе считает клик отклонённым
            return slot >= 0 && slot < slots.size() ? slots.get(slot).getItem().copy() : ItemStack.EMPTY;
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
        MutableComponent out = new net.minecraft.network.chat.TextComponent("");
        for (int i = 0; i < t.parts.size(); i++) {
            out.append(new net.minecraft.network.chat.TextComponent(t.parts.get(i)).withStyle(ChatFormatting.valueOf(t.colors.get(i).name())));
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
        s.setHoverName(new net.minecraft.network.chat.TextComponent(b.name).withStyle(st -> st.withItalic(false).withColor(color)));
        if (b.lore.length > 0) {
            ListTag lore = new ListTag();
            for (String x : b.lore) {
                lore.add(StringTag.valueOf(Component.Serializer.toJson(new net.minecraft.network.chat.TextComponent(x).withStyle(st -> st.withItalic(false).withColor(ChatFormatting.GRAY)))));
            }
            CompoundTag display = s.getOrCreateTagElement("display");
            display.put("Lore", lore);
        }
        return s;
    }
}
