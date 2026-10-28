// Lux data extractor. Our own code: boots the vanilla server classes and dumps ids
// that the --reports generator does not cover. Run via `cargo xtask extract`.
//
// Usage: java -cp <server jar>:<libraries> Extractor.java <out.json> <bundler jar for sha1>
import com.google.gson.GsonBuilder;
import java.lang.reflect.Field;
import java.lang.reflect.Modifier;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.HexFormat;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import net.minecraft.SharedConstants;
import net.minecraft.core.HolderLookup;
import net.minecraft.core.Registry;
import net.minecraft.core.RegistryAccess;
import net.minecraft.network.syncher.EntityDataAccessor;
import net.minecraft.network.syncher.EntityDataSerializer;
import net.minecraft.network.syncher.EntityDataSerializers;
import net.minecraft.resources.RegistryDataLoader;
import net.minecraft.server.Bootstrap;
import net.minecraft.server.RegistryLayer;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.repository.ServerPacksSource;
import net.minecraft.server.packs.resources.MultiPackResourceManager;
import net.minecraft.tags.TagLoader;

public class Extractor {
    // Classes on the player's inheritance chain that define synched data slots.
    static final String[] ENTITY_CLASSES = {
        "net.minecraft.world.entity.Entity",
        "net.minecraft.world.entity.LivingEntity",
        "net.minecraft.world.entity.Avatar",
        "net.minecraft.world.entity.player.Player",
    };

    public static void main(String[] args) throws Exception {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();

        Map<String, Object> out = new LinkedHashMap<>();
        out.put("version", version());
        out.put("server_jar_sha1", sha1(Path.of(args[1])));
        out.put("synced_registries", syncedRegistries());
        out.put("entity_data_serializers", serializers());
        Map<String, Object> accessors = new LinkedHashMap<>();
        for (String c : ENTITY_CLASSES) accessors.put(c, accessors(Class.forName(c)));
        out.put("entity_data_accessors", accessors);

        Files.writeString(Path.of(args[0]), new GsonBuilder().setPrettyPrinting().disableHtmlEscaping().create().toJson(out) + "\n");
        System.exit(0); // bootstrap leaves non-daemon threads behind
    }

    static Map<String, Object> version() {
        var v = SharedConstants.getCurrentVersion();
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("id", v.id());
        m.put("name", v.name());
        m.put("protocol", SharedConstants.getProtocolVersion());
        m.put("data_version", v.dataVersion().version());
        m.put("data_version_series", v.dataVersion().series());
        var res = v.packVersion(PackType.CLIENT_RESOURCES);
        var data = v.packVersion(PackType.SERVER_DATA);
        m.put("resource_pack", List.of(res.major(), res.minor()));
        m.put("data_pack", List.of(data.major(), data.minor()));
        return m;
    }

    static String sha1(Path p) throws Exception {
        return HexFormat.of().formatHex(MessageDigest.getInstance("SHA-1").digest(Files.readAllBytes(p)));
    }

    // Same load path as the dedicated server's world loader, vanilla pack only.
    static List<Object> syncedRegistries() {
        var resources = new MultiPackResourceManager(PackType.SERVER_DATA, List.of(ServerPacksSource.createVanillaPackSource().fullResources()));
        var layers = RegistryLayer.createRegistryAccess();
        List<Registry.PendingTags<?>> staticTags = TagLoader.loadTagsForExistingRegistries(resources, layers.getLayer(RegistryLayer.STATIC));
        List<HolderLookup.RegistryLookup<?>> ctx = TagLoader.buildUpdatedLookups(layers.getAccessForLoading(RegistryLayer.WORLD), staticTags);
        RegistryAccess.Frozen world = RegistryDataLoader.load(resources, ctx, RegistryDataLoader.WORLD_REGISTRIES, Runnable::run).join();

        List<Object> out = new ArrayList<>();
        for (var data : RegistryDataLoader.SYNCHRONIZED_REGISTRIES) {
            var reg = world.lookupOrThrow(data.key());
            List<String> entries = new ArrayList<>();
            reg.listElements().forEach(e -> entries.add(e.key().identifier().toString()));
            Map<String, Object> m = new LinkedHashMap<>();
            m.put("name", data.key().identifier().toString());
            m.put("entries", entries);
            out.add(m);
        }
        return out;
    }

    static List<Object> serializers() throws Exception {
        List<Object> out = new ArrayList<>();
        for (Field f : EntityDataSerializers.class.getDeclaredFields()) {
            if (!Modifier.isStatic(f.getModifiers()) || !EntityDataSerializer.class.isAssignableFrom(f.getType())) continue;
            f.setAccessible(true);
            Map<String, Object> m = new LinkedHashMap<>();
            m.put("id", EntityDataSerializers.getSerializedId((EntityDataSerializer<?>) f.get(null)));
            m.put("name", f.getName());
            out.add(m);
        }
        out.sort((a, b) -> Integer.compare((int) ((Map<?, ?>) a).get("id"), (int) ((Map<?, ?>) b).get("id")));
        return out;
    }

    static List<Object> accessors(Class<?> c) throws Exception {
        List<Object> out = new ArrayList<>();
        for (Field f : c.getDeclaredFields()) {
            if (!Modifier.isStatic(f.getModifiers()) || f.getType() != EntityDataAccessor.class) continue;
            f.setAccessible(true);
            var a = (EntityDataAccessor<?>) f.get(null);
            Map<String, Object> m = new LinkedHashMap<>();
            m.put("id", a.id());
            m.put("name", f.getName());
            m.put("serializer", EntityDataSerializers.getSerializedId(a.serializer()));
            out.add(m);
        }
        out.sort((a, b) -> Integer.compare((int) ((Map<?, ?>) a).get("id"), (int) ((Map<?, ?>) b).get("id")));
        return out;
    }
}
