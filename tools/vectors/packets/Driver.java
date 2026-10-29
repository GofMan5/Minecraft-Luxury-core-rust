// Packet-frame replay through vanilla 26.3 for crates/lux-protocol/tests/fixtures/vanilla_packets.txt.
// Our code; it only *calls* the vanilla server jar and writes the observed verdicts (facts, not source).
//
// Normally run by `cargo test -p lux-protocol --test jvm -- --ignored`, which dumps every frame the
// `via!` checks in tests/packets.rs build, runs this driver and rewrites the fixture. By hand
// (Git Bash, cwd D:/Projects/mc-reference/vanilla, CP = server-inner-26.3.jar + libraries/**.jar):
//   /d/Projects/mc-reference/jdk25/bin/java -cp "$CP" <repo>/tools/vectors/packets/Driver.java frames.txt
//
// Input lines:  `<dispatch>|<hex>` where <dispatch> is the Rust dispatch enum (`Clientbound` = play,
//               `cfg::Serverbound`, `login::Clientbound`, ...) and <hex> is the id VarInt + body.
// Output lines: `<dispatch>|<hex>|<verdict>`; verdict is `OK <type>` (decoded with vanilla codecs,
//               registries loaded, no bytes left over, re-encoded byte-identical), `TRAIL n <type>`,
//               `DIFF <type> <vanilla hex>` or `THROW <exception chain>`.
import io.netty.buffer.ByteBuf;
import io.netty.buffer.Unpooled;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.HexFormat;
import java.util.List;
import java.util.Map;
import net.minecraft.SharedConstants;
import net.minecraft.core.LayeredRegistryAccess;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.component.DataComponentInitializers;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.ProtocolInfo;
import net.minecraft.network.RegistryFriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.Packet;
import net.minecraft.network.protocol.configuration.ConfigurationProtocols;
import net.minecraft.network.protocol.game.GameProtocols;
import net.minecraft.network.protocol.handshake.HandshakeProtocols;
import net.minecraft.network.protocol.login.LoginProtocols;
import net.minecraft.network.protocol.status.StatusProtocols;
import net.minecraft.resources.RegistryDataLoader;
import net.minecraft.server.Bootstrap;
import net.minecraft.server.RegistryLayer;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.repository.PackRepository;
import net.minecraft.server.packs.repository.ServerPacksSource;
import net.minecraft.server.packs.resources.MultiPackResourceManager;
import net.minecraft.tags.TagLoader;

public class Driver {
    static final HexFormat H = HexFormat.of();

    public static void main(String[] args) throws Exception {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        PackRepository repo = ServerPacksSource.createVanillaTrustedRepository();
        repo.reload();
        repo.setSelected(List.of("vanilla"));
        var rm = new MultiPackResourceManager(PackType.SERVER_DATA, repo.openAllSelected());
        LayeredRegistryAccess<RegistryLayer> layers = RegistryLayer.createRegistryAccess();
        var tags = TagLoader.loadTagsForExistingRegistries(rm, layers.getLayer(RegistryLayer.STATIC));
        var lookups = TagLoader.buildUpdatedLookups(layers.getAccessForLoading(RegistryLayer.WORLD), tags);
        RegistryAccess.Frozen world =
                RegistryDataLoader.load(rm, lookups, RegistryDataLoader.WORLD_REGISTRIES, Runnable::run).join();
        RegistryAccess.Frozen all = layers.replaceFrom(RegistryLayer.WORLD, world).compositeAccess();
        // item prototypes, needed by the ItemStack codecs (ReloadableServerResources does this on load)
        BuiltInRegistries.DATA_COMPONENT_INITIALIZERS.build(all).forEach(DataComponentInitializers.PendingComponents::apply);
        var ctx = new GameProtocols.Context() {
            public boolean hasInfiniteMaterials() { return true; }
            public boolean canUseCommandBlocks() { return true; }
        };
        Map<String, ProtocolInfo<?>> protocols = Map.of(
                "handshake::Serverbound", HandshakeProtocols.SERVERBOUND,
                "status::Serverbound", StatusProtocols.SERVERBOUND,
                "status::Clientbound", StatusProtocols.CLIENTBOUND,
                "login::Serverbound", LoginProtocols.SERVERBOUND,
                "login::Clientbound", LoginProtocols.CLIENTBOUND,
                "cfg::Serverbound", ConfigurationProtocols.SERVERBOUND,
                "cfg::Clientbound", ConfigurationProtocols.CLIENTBOUND,
                "Serverbound", GameProtocols.SERVERBOUND_TEMPLATE.bind(RegistryFriendlyByteBuf.decorator(all), ctx),
                "Clientbound", GameProtocols.CLIENTBOUND_TEMPLATE.bind(RegistryFriendlyByteBuf.decorator(all)));

        StringBuilder out = new StringBuilder();
        for (String line : Files.readAllLines(Path.of(args[0]))) {
            if (line.isBlank()) continue;
            String[] f = line.split("[|]");
            out.append(f[0]).append('|').append(f[1]).append('|').append(verdict(protocols.get(f[0]), f[1])).append('\n');
        }
        System.out.print(out);
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    static String verdict(ProtocolInfo<?> info, String hex) {
        try {
            StreamCodec<ByteBuf, Object> codec = (StreamCodec) info.codec();
            ByteBuf in = Unpooled.wrappedBuffer(H.parseHex(hex));
            Object packet = codec.decode(in);
            String type = ((Packet<?>) packet).type().id().toString();
            if (in.readableBytes() > 0) return "TRAIL " + in.readableBytes() + " " + type;
            ByteBuf o = Unpooled.buffer();
            codec.encode(o, packet);
            byte[] b = new byte[o.readableBytes()];
            o.readBytes(b);
            String back = H.formatHex(b);
            return back.equals(hex) ? "OK " + type : "DIFF " + type + " " + back;
        } catch (Throwable t) {
            StringBuilder s = new StringBuilder("THROW");
            for (Throwable c = t; c != null; c = c.getCause()) {
                s.append(" <- ").append(c.getClass().getSimpleName()).append(": ").append(String.valueOf(c.getMessage()).replace('\n', ' ').replace('|', '/'));
            }
            return s.toString();
        }
    }
}
