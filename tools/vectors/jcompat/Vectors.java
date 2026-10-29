// JVM vector generator for crates/lux-jcompat/tests/fixtures. Our code; it only *calls* the JDK,
// fastutil and the vanilla jar, and writes the observed results (facts, not source).
//
// Run (Git Bash, from repo root):
//   R=/d/Projects/mc-reference/vanilla
//   CP="$(find $R/server-inner-26.3.jar $R/libraries -name '*.jar' | xargs -n1 cygpath -w | tr '\n' ';')"
//   /d/Projects/mc-reference/jdk25/bin/java --add-opens java.base/java.util=ALL-UNNAMED \
//       -cp "$CP" tools/vectors/jcompat/Vectors.java crates/lux-jcompat/tests/fixtures
//
// Formats (one record per line, '#' = comment):
//   string_hash.txt  <utf8 hex> <String.hashCode>
//   maps.txt         case <impl> <expected|->  /  p <key> <ret>  /  r <key> <ret>  /
//                    o <capacity> <keys in iteration order...>  /  end
//                    ret: previous value or '-' (maps), true/false (sets)
//   random.txt       src <legacy|xoroshiro> <seed>  /  <op> [args] = <result>
//   mth.txt          <fn> <args...> = <result>   (float/double as raw bits in hex)
//   numbers.txt      d <bits> <Double.toString>  /  f <bits> <Float.toString>

import it.unimi.dsi.fastutil.ints.Int2ObjectOpenHashMap;
import it.unimi.dsi.fastutil.ints.IntOpenHashSet;
import it.unimi.dsi.fastutil.longs.Long2ObjectOpenHashMap;
import it.unimi.dsi.fastutil.longs.LongOpenHashSet;
import it.unimi.dsi.fastutil.objects.Object2ObjectOpenHashMap;
import it.unimi.dsi.fastutil.objects.ObjectOpenHashSet;
import java.io.PrintWriter;
import java.lang.reflect.Field;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.*;
import java.util.function.*;
import net.minecraft.util.Mth;
import net.minecraft.util.RandomSource;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.RandomSupport;
import net.minecraft.world.level.levelgen.XoroshiroRandomSource;

public class Vectors {
    static PrintWriter out(Path dir, String name) throws Exception {
        return new PrintWriter(Files.newBufferedWriter(dir.resolve(name), StandardCharsets.UTF_8));
    }

    public static void main(String[] args) throws Exception {
        Path dir = Path.of(args[0]);
        Files.createDirectories(dir);
        try (PrintWriter w = out(dir, "string_hash.txt")) { stringHash(w); }
        try (PrintWriter w = out(dir, "maps.txt")) { maps(w); }
        try (PrintWriter w = out(dir, "random.txt")) { random(w); }
        try (PrintWriter w = out(dir, "mth.txt")) { mth(w); }
        try (PrintWriter w = out(dir, "numbers.txt")) { numbers(w); }
    }

    // ---------------------------------------------------------------- String.hashCode
    static String hex(byte[] b) {
        StringBuilder sb = new StringBuilder();
        for (byte x : b) sb.append(String.format("%02x", x));
        return sb.length() == 0 ? "-" : sb.toString();
    }

    static void stringHash(PrintWriter w) {
        List<String> s = new ArrayList<>(List.of("", "a", "Aa", "BB", "minecraft:stone", "hello world",
            "été", "привет", "中文", "😀", "a😀b\u0000c",
            "polygenelubricants", "GydZG_", "DESIGNING WORKHOUSES"));
        Random r = new Random(1);
        for (int i = 0; i < 200; i++) {
            int len = r.nextInt(40);
            StringBuilder sb = new StringBuilder();
            while (sb.length() < len) {
                int cp = switch (r.nextInt(4)) {
                    case 0 -> 32 + r.nextInt(95);
                    case 1 -> 0x80 + r.nextInt(0x780);
                    case 2 -> 0x800 + r.nextInt(0xD000);
                    default -> 0x10000 + r.nextInt(0xFFFFF);
                };
                sb.appendCodePoint(cp);
            }
            s.add(sb.toString());
        }
        for (String x : s) w.println(hex(x.getBytes(StandardCharsets.UTF_8)) + " " + x.hashCode());
    }

    // ---------------------------------------------------------------- maps
    static int capacity(Object m) {
        try {
            if (m instanceof HashSet<?> hs) {
                Field f = HashSet.class.getDeclaredField("map");
                f.setAccessible(true);
                m = f.get(hs);
            }
            if (m instanceof HashMap<?, ?>) {
                Field f = HashMap.class.getDeclaredField("table");
                f.setAccessible(true);
                Object[] t = (Object[]) f.get(m);
                return t == null ? 0 : t.length;
            }
            Field f = m.getClass().getDeclaredField("n");
            f.setAccessible(true);
            return f.getInt(m);
        } catch (ReflectiveOperationException e) {
            throw new RuntimeException(e);
        }
    }

    /** A map/set under test with string-token keys. */
    record Sut(Object raw, Function<String, String> put, Function<String, String> rem, Supplier<List<?>> order) {}

    static String ret(Object o) { return o == null ? "-" : o.toString(); }

    static Sut make(String impl, int expected, int[] counter) {
        boolean e = expected >= 0;
        switch (impl) {
            case "jhm_s": {
                HashMap<String, Integer> m = e ? new HashMap<>(expected) : new HashMap<>();
                return new Sut(m, k -> ret(m.put(k, counter[0])), k -> ret(m.remove(k)), () -> new ArrayList<>(m.keySet()));
            }
            case "jhm_i": {
                HashMap<Integer, Integer> m = e ? new HashMap<>(expected) : new HashMap<>();
                return new Sut(m, k -> ret(m.put(Integer.parseInt(k), counter[0])), k -> ret(m.remove(Integer.parseInt(k))), () -> new ArrayList<>(m.keySet()));
            }
            case "jhs_s": {
                HashSet<String> m = e ? new HashSet<>(expected) : new HashSet<>();
                return new Sut(m, k -> "" + m.add(k), k -> "" + m.remove(k), () -> new ArrayList<>(m));
            }
            case "i2o": {
                Int2ObjectOpenHashMap<Integer> m = e ? new Int2ObjectOpenHashMap<>(expected) : new Int2ObjectOpenHashMap<>();
                return new Sut(m, k -> ret(m.put(Integer.parseInt(k), (Integer) counter[0])), k -> ret(m.remove(Integer.parseInt(k))), () -> new ArrayList<>(m.keySet()));
            }
            case "l2o": {
                Long2ObjectOpenHashMap<Integer> m = e ? new Long2ObjectOpenHashMap<>(expected) : new Long2ObjectOpenHashMap<>();
                return new Sut(m, k -> ret(m.put(Long.parseLong(k), (Integer) counter[0])), k -> ret(m.remove(Long.parseLong(k))), () -> new ArrayList<>(m.keySet()));
            }
            case "o2o": {
                Object2ObjectOpenHashMap<String, Integer> m = e ? new Object2ObjectOpenHashMap<>(expected) : new Object2ObjectOpenHashMap<>();
                return new Sut(m, k -> ret(m.put(k, (Integer) counter[0])), k -> ret(m.remove(k)), () -> new ArrayList<>(m.keySet()));
            }
            case "ios": {
                IntOpenHashSet m = e ? new IntOpenHashSet(expected) : new IntOpenHashSet();
                return new Sut(m, k -> "" + m.add(Integer.parseInt(k)), k -> "" + m.remove(Integer.parseInt(k)), () -> new ArrayList<>(m));
            }
            case "los": {
                LongOpenHashSet m = e ? new LongOpenHashSet(expected) : new LongOpenHashSet();
                return new Sut(m, k -> "" + m.add(Long.parseLong(k)), k -> "" + m.remove(Long.parseLong(k)), () -> new ArrayList<>(m));
            }
            case "oos": {
                ObjectOpenHashSet<String> m = e ? new ObjectOpenHashSet<>(expected) : new ObjectOpenHashSet<>();
                return new Sut(m, k -> "" + m.add(k), k -> "" + m.remove(k), () -> new ArrayList<>(m));
            }
            default: throw new IllegalArgumentException(impl);
        }
    }

    /** ops: "+k" put, "-k" remove, "?" emit order. */
    static void runCase(PrintWriter w, String impl, int expected, List<String> ops) {
        int[] counter = {0};
        Sut s = make(impl, expected, counter);
        w.println("case " + impl + " " + (expected < 0 ? "-" : expected));
        for (String op : ops) {
            if (op.equals("?")) {
                StringBuilder sb = new StringBuilder("o " + capacity(s.raw));
                for (Object k : s.order.get()) sb.append(' ').append(k);
                w.println(sb);
                continue;
            }
            counter[0]++;
            String k = op.substring(1);
            if (op.charAt(0) == '+') w.println("p " + k + " " + s.put.apply(k));
            else w.println("r " + k + " " + s.rem.apply(k));
        }
        StringBuilder sb = new StringBuilder("o " + capacity(s.raw));
        for (Object k : s.order.get()) sb.append(' ').append(k);
        w.println(sb);
        w.println("end");
    }

    /** All 2^n strings over {"Aa","BB"}: identical String.hashCode. */
    static List<String> colliding(int n) {
        List<String> r = new ArrayList<>(List.of(""));
        for (int i = 0; i < n; i++) {
            List<String> nx = new ArrayList<>();
            for (String s : r) { nx.add(s + "Aa"); nx.add(s + "BB"); }
            r = nx;
        }
        return r;
    }

    /** Random walk: grow, churn, drain (exercises resize, shrink and backward shift). */
    static List<String> walk(Random r, List<String> pool, int steps, int every) {
        List<String> ops = new ArrayList<>();
        for (int i = 0; i < steps; i++) {
            double phase = (double) i / steps;
            double pPut = phase < 0.4 ? 0.85 : phase < 0.7 ? 0.5 : 0.1;
            String k = pool.get(r.nextInt(pool.size()));
            ops.add((r.nextDouble() < pPut ? "+" : "-") + k);
            if (i % every == every - 1) ops.add("?");
        }
        return ops;
    }

    static List<String> strPool(Random r, int n) {
        List<String> pool = new ArrayList<>();
        for (int i = 0; i < n; i++) {
            int len = 1 + r.nextInt(6);
            StringBuilder sb = new StringBuilder();
            for (int j = 0; j < len; j++) sb.append((char) ('a' + r.nextInt(26)));
            pool.add(sb.toString());
        }
        pool.addAll(colliding(3));
        return pool;
    }

    static List<String> plusAll(Collection<?> keys) {
        List<String> ops = new ArrayList<>();
        for (Object k : keys) ops.add("+" + k);
        return ops;
    }

    static void maps(PrintWriter w) {
        Random r = new Random(42);
        // java.util.HashMap / HashSet
        for (int exp : new int[] {-1, 0, 3, 100}) {
            List<String> ops = new ArrayList<>();
            for (int i = 0; i < 100; i++) { ops.add("+" + (i * 7 - 50)); if (i % 13 == 0) ops.add("?"); }
            for (int i = 0; i < 100; i += 3) ops.add("-" + (i * 7 - 50));
            runCase(w, "jhm_i", exp, ops);
        }
        runCase(w, "jhm_s", -1, walk(r, strPool(r, 400), 2000, 200));
        runCase(w, "jhs_s", -1, walk(r, strPool(r, 200), 800, 100));
        // treeified bins: equal hashes (String compareTo) ...
        {
            List<String> ops = new ArrayList<>(plusAll(colliding(5)));
            ops.add("?");
            List<String> c = colliding(5);
            for (int i = 0; i < c.size(); i += 2) { ops.add("-" + c.get(i)); ops.add("?"); }
            ops.addAll(plusAll(colliding(4)));
            ops.add("?");
            for (int i = 0; i < 200; i++) ops.add("+k" + i);   // resize → split of the tree bin
            ops.add("?");
            for (String s : c) ops.add("-" + s);
            ops.add("?");
            runCase(w, "jhm_s", -1, ops);
            List<String> sh = new ArrayList<>(plusAll(colliding(6)));
            Collections.shuffle(sh, r);
            sh.add("?");
            runCase(w, "jhm_s", 64, sh);
        }
        // ... and same bucket, different hashes (Integer compareTo), incl. resize splits
        {
            List<String> ops = new ArrayList<>();
            for (int i = 0; i < 40; i++) { ops.add("+" + (i * 1024)); ops.add("?"); }
            for (int i = 0; i < 300; i++) ops.add("+" + i);
            ops.add("?");
            for (int i = 0; i < 40; i += 3) { ops.add("-" + (i * 1024)); ops.add("?"); }
            runCase(w, "jhm_i", -1, ops);
            List<String> ops2 = new ArrayList<>();
            for (int i = 0; i < 30; i++) ops2.add("+" + (i * 64 + (i % 2) * 1_000_000_000));
            ops2.add("?");
            for (int i = 0; i < 30; i++) { ops2.add("-" + (i * 64 + (i % 2) * 1_000_000_000)); if (i % 4 == 0) ops2.add("?"); }
            runCase(w, "jhm_i", 64, ops2);
        }

        // fastutil
        List<String> ints = new ArrayList<>(List.of("0", "1", "-1", "" + Integer.MIN_VALUE, "" + Integer.MAX_VALUE));
        for (int i = 0; i < 600; i++) ints.add("" + (r.nextBoolean() ? r.nextInt() : r.nextInt(2000) - 1000));
        List<String> longs = new ArrayList<>(List.of("0", "1", "-1", "" + Long.MIN_VALUE, "" + Long.MAX_VALUE, "4294967296"));
        for (int i = 0; i < 600; i++) longs.add("" + (r.nextBoolean() ? r.nextLong() : (long) (r.nextInt(2000) - 1000) << (r.nextInt(3) * 16)));
        List<String> strs = strPool(r, 600);
        for (int exp : new int[] {-1, 0, 1, 3, 100}) {
            runCase(w, "i2o", exp, walk(r, ints, 2500, 400));
            runCase(w, "l2o", exp, walk(r, longs, 2500, 400));
            runCase(w, "o2o", exp, walk(r, strs, 2500, 400));
        }
        runCase(w, "ios", -1, walk(r, ints, 1500, 300));
        runCase(w, "los", -1, walk(r, longs, 1500, 300));
        runCase(w, "oos", -1, walk(r, strs, 1500, 300));
        // sequential keys (entity ids), null key early and late, full drain → repeated shrinks
        for (String impl : new String[] {"i2o", "l2o", "ios"}) {
            List<String> ops = new ArrayList<>(List.of("+0"));
            for (int i = 1; i <= 2000; i++) { ops.add("+" + i); if (i % 1000 == 0) ops.add("?"); }
            ops.add("-0");
            for (int i = 2000; i >= 1; i -= 1) { ops.add("-" + i); if (i % 400 == 0 || i < 40) ops.add("?"); }
            ops.add("+0");
            ops.add("?");
            runCase(w, impl, -1, ops);
        }
    }

    // ---------------------------------------------------------------- random
    static String f(float x) { return String.format("%08x", Float.floatToRawIntBits(x)); }
    static String d(double x) { return String.format("%016x", Double.doubleToRawLongBits(x)); }

    static void script(PrintWriter w, RandomSource s) {
        int[] bounds = {1, 2, 3, 7, 16, 100, 1 << 30, (1 << 30) + 1, Integer.MAX_VALUE};
        for (int round = 0; round < 6; round++) {
            w.println("next_int = " + s.nextInt());
            for (int b : bounds) w.println("next_int_bounded " + b + " = " + s.nextInt(b));
            w.println("next_long = " + s.nextLong());
            w.println("next_boolean = " + s.nextBoolean());
            w.println("next_float = " + f(s.nextFloat()));
            w.println("next_double = " + d(s.nextDouble()));
            w.println("next_gaussian = " + d(s.nextGaussian()));
            w.println("next_gaussian = " + d(s.nextGaussian()));
            w.println("next_int_between_inclusive -5 10 = " + s.nextIntBetweenInclusive(-5, 10));
            w.println("next_int_range -100 " + (100 + round) + " = " + s.nextInt(-100, 100 + round));
            w.println("triangle 0 1 = " + d(s.triangle(0.0, 1.0)));
            w.println("triangle_f32 2 3 = " + f(s.triangle(2.0f, 3.0f)));
            s.consumeCount(3);
            w.println("consume_count 3 = " + s.nextInt());
        }
        RandomSource fk = s.fork();
        w.println("fork = " + fk.nextLong() + " " + fk.nextInt(10) + " " + s.nextLong());
        var pos = s.forkPositional();
        w.println("positional_at 1 -2 3 = " + pos.at(1, -2, 3).nextLong() + " " + pos.at(-30000000, 64, 29999999).nextInt());
        w.println("positional_hash minecraft:test = " + pos.fromHashOf("minecraft:test").nextLong());
        w.println("positional_seed 12345 = " + pos.fromSeed(12345L).nextLong());
        s.setSeed(42L);
        w.println("set_seed 42 = " + s.nextInt() + " " + s.nextLong());
    }

    static void random(PrintWriter w) {
        long[] seeds = {0L, 1L, -1L, 42L, 0x5DEECE66DL, Long.MIN_VALUE, Long.MAX_VALUE, 8675309L};
        for (long seed : seeds) {
            w.println("src legacy " + seed);
            script(w, new LegacyRandomSource(seed));
            w.println("src xoroshiro " + seed);
            script(w, new XoroshiroRandomSource(seed));
        }
        for (long seed : seeds) {
            var a = RandomSupport.upgradeSeedTo128bit(seed);
            var b = RandomSupport.upgradeSeedTo128bitUnmixed(seed);
            w.println("support mix_stafford13 " + seed + " = " + RandomSupport.mixStafford13(seed));
            w.println("support upgrade " + seed + " = " + a.seedLo() + " " + a.seedHi());
            w.println("support upgrade_unmixed " + seed + " = " + b.seedLo() + " " + b.seedHi());
        }
        for (String s : new String[] {"", "minecraft:test", "octave_-3", "é"}) {
            var h = RandomSupport.seedFromHashOf(s);
            w.println("support seed_from_hash_of " + hex(s.getBytes(StandardCharsets.UTF_8)) + " = " + h.seedLo() + " " + h.seedHi());
        }
    }

    // ---------------------------------------------------------------- Mth
    static void mth(PrintWriter w) {
        double[] ds = {0.0, -0.0, 0.5, -0.5, 1.0, -1.0, 0.9999999999999999, -0.9999999999999999, 1e-300, -1e-300,
            2.5, -2.5, 179.99999, 180.0, -180.0, 180.00001, 359.9, 360.0, 720.5, -720.5, 1e7, -1e7, 1e10, -1e10,
            2147483647.5, -2147483648.5, 1e19, -1e19, 9.3e18, Math.PI, -Math.PI, Math.PI / 2, 1000.0 * Math.PI,
            Double.MAX_VALUE, -Double.MAX_VALUE, Double.MIN_VALUE, Double.POSITIVE_INFINITY, Double.NEGATIVE_INFINITY, Double.NaN};
        float[] fs = new float[ds.length];
        for (int i = 0; i < ds.length; i++) fs[i] = (float) ds[i];
        int[] is = {0, 1, -1, 2, 3, 7, 8, 9, 15, 16, 17, 180, 181, -180, -181, 359, 360, 361, 1000, -1000, 1 << 20, (1 << 30) + 1,
            Integer.MAX_VALUE, Integer.MIN_VALUE, Integer.MIN_VALUE + 1};
        for (double x : ds) {
            w.println("sin " + d(x) + " = " + f(Mth.sin(x)));
            w.println("cos " + d(x) + " = " + f(Mth.cos(x)));
            w.println("floor " + d(x) + " = " + Mth.floor(x));
            w.println("lfloor " + d(x) + " = " + Mth.lfloor(x));
            w.println("ceil " + d(x) + " = " + Mth.ceil(x));
            w.println("wrap_degrees_f64 " + d(x) + " = " + d(Mth.wrapDegrees(x)));
            w.println("frac " + d(x) + " = " + d(Mth.frac(x)));
            w.println("fast_inv_sqrt " + d(x) + " = " + d(Mth.fastInvSqrt(x)));
            for (double y : new double[] {1.0, -1.0, 0.0, -0.0, 3.0, Double.NaN})
                w.println("atan2 " + d(x) + " " + d(y) + " = " + d(Mth.atan2(x, y)));
            w.println("positive_modulo " + d(x) + " 360 = " + d(Mth.positiveModulo(x, 360.0)));
        }
        for (float x : fs) {
            w.println("floor_f32 " + f(x) + " = " + Mth.floor(x));
            w.println("ceil_f32 " + f(x) + " = " + Mth.ceil(x));
            w.println("wrap_degrees " + f(x) + " = " + f(Mth.wrapDegrees(x)));
            w.println("pack_degrees " + f(x) + " = " + Mth.packDegrees(x));
            w.println("frac_f32 " + f(x) + " = " + f(Mth.frac(x)));
            w.println("fast_inv_cube_root " + f(x) + " = " + f(Mth.fastInvCubeRoot(x)));
            w.println("positive_modulo_f32 " + f(x) + " 360 = " + f(Mth.positiveModulo(x, 360.0f)));
        }
        for (int b = -128; b < 128; b += 7) w.println("unpack_degrees " + b + " = " + f(Mth.unpackDegrees((byte) b)));
        for (int x : is) {
            w.println("wrap_degrees_i32 " + x + " = " + Mth.wrapDegrees(x));
            w.println("wrap_degrees_i64 " + x + " = " + f(Mth.wrapDegrees((long) x * 4099L)));
            w.println("murmur_hash3_mixer " + x + " = " + Mth.murmurHash3Mixer(x));
            if (x > 0) {
                w.println("smallest_encompassing_power_of_two " + x + " = " + Mth.smallestEncompassingPowerOfTwo(x));
                w.println("ceillog2 " + x + " = " + Mth.ceillog2(x));
                w.println("log2 " + x + " = " + Mth.log2(x));
            }
            for (int m : new int[] {1, 3, 16, -16, 360}) {
                w.println("positive_modulo_i32 " + x + " " + m + " = " + Mth.positiveModulo(x, m));
                w.println("floor_div " + x + " " + m + " = " + Mth.floorDiv(x, m));
            }
            w.println("get_seed " + x + " " + (x / 3) + " " + (-x) + " = " + Mth.getSeed(x, x / 3, -x));
        }
        // the whole sin table, compressed to a checksum per 4096-entry block
        for (int blk = 0; blk < 16; blk++) {
            long h = 0;
            for (int i = blk * 4096; i < (blk + 1) * 4096; i++) h = h * 31 + Float.floatToRawIntBits(Mth.sin(i * (Math.PI * 2 / 65536.0)));
            w.println("sin_table_block " + blk + " = " + h);
        }
    }

    // ---------------------------------------------------------------- Double/Float.toString
    static void numbers(PrintWriter w) {
        List<Double> ds = new ArrayList<>(List.of(
            0.0, -0.0, 1.0, -1.0, 0.1, 0.5, 1e-3, 9.999e-4, 1e7, 9999999.999, 1e-5, 123456789.0, 1e21, 1e22,
            1e23, 2e-323, Double.MIN_VALUE, Double.MIN_NORMAL, Double.MAX_VALUE, 1.0 / 3, 2.0 / 3, 100.0,
            Double.POSITIVE_INFINITY, Double.NEGATIVE_INFINITY, Double.NaN, 4.35, 0.3, 5e-324, 1.7976931348623157e308));
        Random rnd = new Random(42);
        for (int i = 0; i < 300; i++) {
            ds.add(Double.longBitsToDouble(rnd.nextLong()));
            ds.add((rnd.nextDouble() - 0.5) * Math.pow(10, rnd.nextInt(30) - 10));
        }
        // Every power of two and its neighbours: the lopsided rounding interval there is where
        // "shortest" and "closest" disagree. Then the ends of the plain-notation range.
        for (int i = 0; i < 2098; i++) {
            long bits = i < 52 ? 1L << i : (long) (i - 51) << 52;
            for (long b : new long[] {bits - 1, bits, bits + 1}) {
                ds.add(Double.longBitsToDouble(b));
            }
        }
        for (double d : new double[] {1e-3, 1e7}) {
            ds.add(Math.nextDown(d));
            ds.add(Math.nextUp(d));
        }
        for (double d : ds) {
            w.println(String.format("d %016x %s", Double.doubleToRawLongBits(d), Double.toString(d)));
        }
        List<Float> fs = new ArrayList<>(List.of(
            0.0f, -0.0f, 1.0f, 0.1f, 1e-3f, 9.999e-4f, 1e7f, 9999999f, 1e10f, Float.MIN_VALUE,
            Float.MIN_NORMAL, Float.MAX_VALUE, 1.0f / 3, 16777216f, 16777217f, 2.5f, -1.5f, 1.4e-45f,
            Float.POSITIVE_INFINITY, Float.NaN));
        for (int i = 0; i < 300; i++) {
            fs.add(Float.intBitsToFloat(rnd.nextInt()));
            fs.add((float) ((rnd.nextDouble() - 0.5) * Math.pow(10, rnd.nextInt(20) - 6)));
        }
        for (int i = 0; i < 277; i++) {
            int bits = i < 23 ? 1 << i : (i - 22) << 23;
            for (int b : new int[] {bits - 1, bits, bits + 1}) {
                fs.add(Float.intBitsToFloat(b));
            }
        }
        for (float f : new float[] {1e-3f, 1e7f}) {
            fs.add(Math.nextDown(f));
            fs.add(Math.nextUp(f));
        }
        for (float f : fs) {
            w.println(String.format("f %08x %s", Float.floatToRawIntBits(f), Float.toString(f)));
        }
    }
}
