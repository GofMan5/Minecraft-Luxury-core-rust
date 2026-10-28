// Reference-vector generator for lux-protocol (our code, calls the vanilla jar).
// Run by `cargo test -p lux-protocol --test jvm -- --ignored`; prints `kind|input|output` lines.
import io.netty.buffer.ByteBuf;
import io.netty.buffer.Unpooled;
import java.math.BigInteger;
import java.security.KeyFactory;
import java.security.spec.X509EncodedKeySpec;
import java.util.BitSet;
import java.util.HexFormat;
import java.util.zip.Deflater;
import javax.crypto.Cipher;
import javax.crypto.spec.IvParameterSpec;
import javax.crypto.spec.SecretKeySpec;
import net.minecraft.network.LpVec3;
import net.minecraft.network.Utf8String;
import net.minecraft.network.VarInt;
import net.minecraft.network.VarLong;
import net.minecraft.util.Crypt;
import net.minecraft.util.Mth;
import net.minecraft.world.phys.Vec3;

public class Vectors {
    static final HexFormat H = HexFormat.of();

    static String bytes(ByteBuf b) {
        byte[] a = new byte[b.readableBytes()];
        b.getBytes(b.readerIndex(), a);
        return H.formatHex(a);
    }

    static String utf16(String s) {
        StringBuilder sb = new StringBuilder();
        for (char c : s.toCharArray()) sb.append(String.format("%04x", (int) c));
        return sb.toString();
    }

    public static void main(String[] args) throws Exception {
        for (int v : new int[] {0, 1, 2, 127, 128, 255, 25565, 2097151, 2097152, Integer.MAX_VALUE, -1, Integer.MIN_VALUE}) {
            System.out.println("varint|" + v + "|" + bytes(VarInt.write(Unpooled.buffer(), v)));
        }
        for (long v : new long[] {0, 1, 127, 128, Integer.MAX_VALUE, Long.MAX_VALUE, -1, Integer.MIN_VALUE, Long.MIN_VALUE}) {
            System.out.println("varlong|" + v + "|" + bytes(VarLong.write(Unpooled.buffer(), v)));
        }
        for (String s : new String[] {"", "hello", "\u00e9\u20ac", "\ud83d\ude00x"}) {
            ByteBuf b = Unpooled.buffer();
            Utf8String.write(b, s, 32767);
            System.out.println("string_w|" + utf16(s) + "|" + bytes(b));
        }
        // malformed UTF-8: how many replacement characters does decoding produce?
        for (String hex : new String[] {"ff", "c3", "e282", "f09f98", "eda080", "c0af", "f4908080", "61ff62e2ff"}) {
            byte[] raw = H.parseHex(hex);
            ByteBuf b = Unpooled.buffer();
            VarInt.write(b, raw.length);
            b.writeBytes(raw);
            System.out.println("string_r|" + hex + "|" + utf16(Utf8String.read(b, 32767)));
        }
        // fuzz: random short byte strings heavy in non-ASCII lead/continuation bytes
        java.util.Random rnd = new java.util.Random(777);
        for (int k = 0; k < 4000; k++) {
            byte[] raw = new byte[rnd.nextInt(7)];
            for (int i = 0; i < raw.length; i++) {
                int pick = rnd.nextInt(4);
                raw[i] = (byte) (pick == 0 ? 0x61 : pick == 1 ? 0x80 + rnd.nextInt(64) : pick == 2 ? 0xc0 + rnd.nextInt(64) : rnd.nextInt(256));
            }
            ByteBuf b = Unpooled.buffer();
            VarInt.write(b, raw.length);
            b.writeBytes(raw);
            System.out.println("string_r|" + H.formatHex(raw) + "|" + utf16(Utf8String.read(b, 32767)));
        }
        for (float f : new float[] {0f, 1.40625f, 90f, -90f, 180f, 359.9f, 360f, -0.1f, 720.5f, 1e10f, -1e10f, Float.NaN}) {
            System.out.println("angle|" + Integer.toHexString(Float.floatToRawIntBits(f)) + "|" + (Mth.packDegrees(f) & 0xff));
        }
        for (int b = -128; b < 128; b += 37) {
            System.out.println("unangle|" + b + "|" + Integer.toHexString(Float.floatToRawIntBits(Mth.unpackDegrees((byte) b))));
        }
        double[][] vecs = {
            {0, 0, 0}, {1e-6, 0, 0}, {0.5, -0.25, 1}, {3, -2, 1.5}, {4, 0, 0}, {-17.3, 100.01, 0.001},
            {1e9, -1e9, 3}, {1e12, 0, 0}, {Double.NaN, 1, Double.POSITIVE_INFINITY}, {0.123456, 0.654321, -0.999}
        };
        for (double[] v : vecs) {
            ByteBuf b = Unpooled.buffer();
            LpVec3.write(b, new Vec3(v[0], v[1], v[2]));
            String enc = bytes(b);
            Vec3 back = LpVec3.read(b);
            System.out.println("lpvec3|" + Long.toHexString(Double.doubleToRawLongBits(v[0])) + "," + Long.toHexString(Double.doubleToRawLongBits(v[1])) + ","
                + Long.toHexString(Double.doubleToRawLongBits(v[2])) + "|" + enc + "|" + Long.toHexString(Double.doubleToRawLongBits(back.x)) + ","
                + Long.toHexString(Double.doubleToRawLongBits(back.y)) + "," + Long.toHexString(Double.doubleToRawLongBits(back.z)));
        }
        int[][] bitsets = {{}, {0}, {7}, {8}, {63}, {64}, {0, 5, 64, 130}, {200}};
        for (int[] bits : bitsets) {
            BitSet s = new BitSet();
            for (int i : bits) s.set(i);
            StringBuilder longs = new StringBuilder();
            for (long l : s.toLongArray()) longs.append(String.format("%016x", l));
            System.out.println("bitset|" + java.util.Arrays.toString(bits).replace(" ", "") + "|" + H.formatHex(s.toByteArray()) + "|" + longs);
        }
        // AES/CFB8 with IV = key, one continuous stream across two update() calls
        byte[] key = H.parseHex("000102030405060708090a0b0c0d0e0f");
        Cipher c = Cipher.getInstance("AES/CFB8/NoPadding");
        c.init(Cipher.ENCRYPT_MODE, new SecretKeySpec(key, "AES"), new IvParameterSpec(key));
        byte[] plain = "The quick brown fox jumps over the lazy dog".getBytes("UTF-8");
        byte[] p1 = c.update(plain, 0, 10);
        byte[] p2 = c.update(plain, 10, plain.length - 10);
        System.out.println("cfb8|" + H.formatHex(key) + "," + H.formatHex(plain) + "|" + H.formatHex(p1) + H.formatHex(p2));
        // server hash with a real SPKI key
        var kp = Crypt.generateKeyPair();
        byte[] der = kp.getPublic().getEncoded();
        var pub = KeyFactory.getInstance("RSA").generatePublic(new X509EncodedKeySpec(der));
        for (String id : new String[] {"", "abc\u00ff\u0100"}) {
            String hash = new BigInteger(Crypt.digestData(id, pub, new SecretKeySpec(key, "AES"))).toString(16);
            System.out.println("server_hash|" + utf16(id) + "," + H.formatHex(key) + "," + H.formatHex(der) + "|" + hash);
        }
        // a vanilla-compatible zlib stream (Deflater defaults) must decompress on our side
        byte[] payload = new byte[600];
        for (int i = 0; i < payload.length; i++) payload[i] = (byte) (i * 7 % 13);
        Deflater d = new Deflater();
        d.setInput(payload);
        d.finish();
        byte[] out = new byte[2048];
        int n = d.deflate(out);
        System.out.println("zlib|" + H.formatHex(payload) + "|" + H.formatHex(out, 0, n));
    }
}
