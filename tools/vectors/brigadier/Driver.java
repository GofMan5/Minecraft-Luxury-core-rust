// JVM vector generator for crates/lux-brigadier/tests/fixtures. Our code; it only *calls* the
// brigadier jar and the JDK and writes the observed results (facts, not source).
//
// Run (Git Bash, from repo root):
//   /d/Projects/mc-reference/jdk25/bin/java -cp D:/Projects/mc-reference/vanilla/libs/brigadier-1.3.11.jar \
//       tools/vectors/brigadier/Driver.java crates/lux-brigadier/tests/fixtures
//
// The command tree in tree() is mirrored by crates/lux-brigadier/tests/vectors.rs; the Rust test
// renders the same text and diffs it against these files.
//
// Files:
//   dispatch.txt   per (source, input): parse state (cursor, nodes, args, errors, child contexts),
//                  ResultConsumer calls and the execute result / exception message
//   suggest.txt    completion suggestions at a cursor
//   usage.txt      getAllUsage / getSmartUsage / getPath / findAmbiguities
//   reader.txt     StringReader reads: value (doubles/floats as raw bits) or message, end cursor
//   numbers.txt    Double.toString / Float.toString keyed by raw bits

import static com.mojang.brigadier.arguments.BoolArgumentType.bool;
import static com.mojang.brigadier.arguments.BoolArgumentType.getBool;
import static com.mojang.brigadier.arguments.DoubleArgumentType.doubleArg;
import static com.mojang.brigadier.arguments.DoubleArgumentType.getDouble;
import static com.mojang.brigadier.arguments.FloatArgumentType.floatArg;
import static com.mojang.brigadier.arguments.FloatArgumentType.getFloat;
import static com.mojang.brigadier.arguments.IntegerArgumentType.getInteger;
import static com.mojang.brigadier.arguments.IntegerArgumentType.integer;
import static com.mojang.brigadier.arguments.LongArgumentType.getLong;
import static com.mojang.brigadier.arguments.LongArgumentType.longArg;
import static com.mojang.brigadier.arguments.StringArgumentType.getString;
import static com.mojang.brigadier.arguments.StringArgumentType.greedyString;
import static com.mojang.brigadier.arguments.StringArgumentType.string;
import static com.mojang.brigadier.arguments.StringArgumentType.word;

import com.mojang.brigadier.CommandDispatcher;
import com.mojang.brigadier.LiteralMessage;
import com.mojang.brigadier.ParseResults;
import com.mojang.brigadier.arguments.ArgumentType;
import com.mojang.brigadier.builder.LiteralArgumentBuilder;
import com.mojang.brigadier.builder.RequiredArgumentBuilder;
import com.mojang.brigadier.StringReader;
import com.mojang.brigadier.context.CommandContextBuilder;
import com.mojang.brigadier.context.ParsedArgument;
import com.mojang.brigadier.context.ParsedCommandNode;
import com.mojang.brigadier.exceptions.CommandSyntaxException;
import com.mojang.brigadier.exceptions.SimpleCommandExceptionType;
import com.mojang.brigadier.suggestion.Suggestion;
import com.mojang.brigadier.suggestion.Suggestions;
import com.mojang.brigadier.tree.CommandNode;
import java.io.PrintWriter;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.*;

public class Driver {
    static final SimpleCommandExceptionType BOOM = new SimpleCommandExceptionType(new LiteralMessage("boom"));
    static final List<String> LOG = new ArrayList<>();

    static LiteralArgumentBuilder<Integer> literal(String name) {
        return LiteralArgumentBuilder.literal(name);
    }

    static <T> RequiredArgumentBuilder<Integer, T> argument(String name, ArgumentType<T> type) {
        return RequiredArgumentBuilder.argument(name, type);
    }

    static CommandDispatcher<Integer> tree() {
        CommandDispatcher<Integer> d = new CommandDispatcher<>();
        d.register(literal("int").then(argument("i", integer(-10, 10)).executes(c -> getInteger(c, "i"))));
        d.register(literal("long").then(argument("l", longArg(-10, 10)).executes(c -> (int) getLong(c, "l"))));
        d.register(literal("float").then(argument("f", floatArg(-1.5f, 2.5f)).executes(c -> (int) (getFloat(c, "f") * 100))));
        d.register(literal("double").then(argument("d", doubleArg()).executes(c -> (int) (getDouble(c, "d") * 10))));
        d.register(literal("bool").then(argument("b", bool()).executes(c -> getBool(c, "b") ? 1 : 0)));
        d.register(literal("word").then(argument("w", word()).executes(c -> getString(c, "w").length())));
        d.register(literal("quoted").then(argument("s", string()).executes(c -> getString(c, "s").length())));
        d.register(literal("greedy").then(argument("g", greedyString()).executes(c -> getString(c, "g").length())));
        d.register(literal("admin").requires(s -> s >= 2).executes(c -> 42)
            .then(literal("kick").then(argument("target", word()).executes(c -> 7))));
        d.register(literal("opt").executes(c -> 1)
            .then(argument("a", integer()).executes(c -> getInteger(c, "a"))
                .then(argument("b", integer())
                    .then(literal("end").executes(c -> getInteger(c, "a") + getInteger(c, "b"))))));
        CommandNode<Integer> intNode = d.getRoot().getChild("int");
        d.register(literal("again").redirect(d.getRoot()));
        d.register(literal("alias").redirect(intNode));
        d.register(literal("as").then(argument("n", integer()).redirect(d.getRoot(), c -> getInteger(c, "n"))));
        d.register(literal("fork").fork(d.getRoot(), c -> List.of(1, 2, 3)));
        d.register(literal("fail").executes(c -> { throw BOOM.create(); }));
        d.register(literal("suggest").then(argument("x", word()).suggests((c, b) -> {
            b.suggest("alpha");
            b.suggest("beta", new LiteralMessage("B"));
            b.suggest(5);
            return b.buildFuture();
        }).executes(c -> 3)));
        d.register(literal("MiXeD").executes(c -> 9));
        d.register(literal("empty"));
        d.register(literal("amb")
            .then(argument("a", integer()).executes(c -> 1))
            .then(argument("b", word()).executes(c -> 2))
            .then(literal("1").executes(c -> 3)));
        d.setConsumer((c, ok, r) -> LOG.add("  consumer " + ok + " " + r));
        return d;
    }

    static final String[] DISPATCH = {
        "", "int 5", "int 11", "int -11", "int abc", "int 5 6", "int", "int ", "int  5", "intx", "nope",
        "long -10", "long 3000000000", "float 2.5", "float 2.6", "float -1.5001", "float 1.", "double 1e5",
        "double -.5", "double 12345678.9", "double 0.1", "double 1" + "0".repeat(400), "double .", "double -",
        "bool true", "bool TRUE", "bool yes", "word hello_world", "word a.b+c-d", "word h\u00e9llo",
        "quoted \"hi there\"", "quoted 'single \\' esc'", "quoted \"unterminated", "quoted \"bad \\x\"",
        "quoted plain", "quoted \"a\"b", "quoted \"\ud83d\ude00 emoji\" ", "greedy anything goes \"here\" \ud83d\ude00",
        "admin", "admin kick bob", "admin kick", "opt", "opt 1", "opt 1 2", "opt 1 2 end", "opt 1 2 nope",
        "again int 3", "again again admin", "alias 4", "alias", "as 2 admin", "as 2 admin kick x", "as x",
        "fork admin", "fork fail", "fork int 3", "as 1 fork int 2", "fail", "suggest q", "MiXeD", "mixed",
        "empty", "amb 1", "amb 5", "amb x", "amb -3", "int 5 ", " int 5", "word \ud83d\ude00",
    };

    static final String[] SUGGEST = {
        "", "i", "in", "int", "int ", "int 1", "b", "bool ", "bool t", "bool F", "a", "admin ", "admin k",
        "suggest ", "suggest a", "m", "MI", "opt 1 2 ", "again ", "again a", "alias ", "as 1 ", "fork a",
        "amb ", "x", "word \ud83d\ude00", "quoted \"\ud83d\ude00 ",
    };

    static final Object[][] SUGGEST_AT = {
        {"int 5", 2}, {"admin kick bob", 6}, {"bool true", 5}, {"again int 3", 7}, {"as 1 admin", 3},
    };

    static String range(int s, int e) {
        return s + ".." + e;
    }

    static void context(PrintWriter w, String label, CommandContextBuilder<Integer> c) {
        List<String> nodes = new ArrayList<>();
        for (ParsedCommandNode<Integer> n : c.getNodes()) {
            nodes.add(n.getNode().getName() + "@" + range(n.getRange().getStart(), n.getRange().getEnd()));
        }
        List<String> args = new ArrayList<>();
        for (Map.Entry<String, ParsedArgument<Integer, ?>> a : c.getArguments().entrySet()) {
            args.add(a.getKey() + "@" + range(a.getValue().getRange().getStart(), a.getValue().getRange().getEnd()));
        }
        w.println("  " + label + " range=" + range(c.getRange().getStart(), c.getRange().getEnd())
            + " nodes=" + nodes + " args=" + args);
        if (c.getChild() != null) {
            context(w, "child", c.getChild());
        }
    }

    static void dispatch(PrintWriter w) {
        CommandDispatcher<Integer> d = tree();
        for (int source : new int[] {0, 2}) {
            for (String input : DISPATCH) {
                w.println("case " + source + " [" + input + "]");
                ParseResults<Integer> p = d.parse(input, source);
                w.println("  reader cursor=" + p.getReader().getCursor());
                context(w, "context", p.getContext());
                for (Map.Entry<CommandNode<Integer>, CommandSyntaxException> e : p.getExceptions().entrySet()) {
                    w.println("  error " + e.getKey().getName() + ": " + e.getValue().getMessage());
                }
                LOG.clear();
                String result;
                try {
                    result = "ok " + d.execute(p);
                } catch (CommandSyntaxException e) {
                    result = "err " + e.getMessage() + " @" + e.getCursor();
                }
                LOG.forEach(w::println);
                w.println("  exec " + result);
            }
        }
    }

    static void suggestions(PrintWriter w, CommandDispatcher<Integer> d, int source, String input, int cursor) {
        Suggestions s = d.getCompletionSuggestions(d.parse(input, source), cursor).join();
        List<String> list = new ArrayList<>();
        for (Suggestion x : s.getList()) {
            list.add(range(x.getRange().getStart(), x.getRange().getEnd()) + ":" + x.getText()
                + (x.getTooltip() == null ? "" : "(" + x.getTooltip().getString() + ")"));
        }
        w.println("suggest " + source + " [" + input + "] @" + cursor);
        w.println("  " + range(s.getRange().getStart(), s.getRange().getEnd()) + " " + list);
    }

    static void suggest(PrintWriter w) {
        CommandDispatcher<Integer> d = tree();
        for (int source : new int[] {0, 2}) {
            for (String input : SUGGEST) {
                suggestions(w, d, source, input, input.length());
            }
            for (Object[] at : SUGGEST_AT) {
                suggestions(w, d, source, (String) at[0], (Integer) at[1]);
            }
        }
    }

    static void usage(PrintWriter w) {
        CommandDispatcher<Integer> d = tree();
        String[][] nodes = {{}, {"admin"}, {"opt"}, {"amb"}};
        for (String[] path : nodes) {
            CommandNode<Integer> node = d.findNode(Arrays.asList(path));
            for (int source : new int[] {0, 2}) {
                for (boolean restricted : new boolean[] {false, true}) {
                    w.println("all " + Arrays.toString(path) + " " + source + " " + restricted);
                    for (String line : d.getAllUsage(node, source, restricted)) {
                        w.println("  [" + line + "]");
                    }
                }
                w.println("smart " + Arrays.toString(path) + " " + source);
                for (Map.Entry<CommandNode<Integer>, String> e : d.getSmartUsage(node, source).entrySet()) {
                    w.println("  " + e.getKey().getName() + " [" + e.getValue() + "]");
                }
            }
        }
        String[][] paths = {{"admin", "kick", "target"}, {"opt", "a", "b", "end"}, {"again"}, {"nope"}, {}};
        for (String[] path : paths) {
            CommandNode<Integer> node = d.findNode(Arrays.asList(path));
            w.println("path " + Arrays.toString(path) + " -> "
                + (node == null ? "none" : d.getPath(node).toString()));
        }
        d.findAmbiguities((parent, child, sibling, inputs) -> w.println(
            "ambiguity " + parent.getName() + " " + child.getName() + " " + sibling.getName() + " " + inputs));
    }

    interface Read {
        String run(StringReader r) throws CommandSyntaxException;
    }

    static void reader(PrintWriter w) {
        String[] inputs = {
            "", "0", "123", "-123", "2147483647", "2147483648", "-2147483648", "-", ".", "1.", ".5", "-.5",
            "1.2.3", "12abc", "1-2", "9223372036854775807", "9223372036854775808", "1e5", "0.1",
            "340282350000000000000000000000000000000.0", "1" + "0".repeat(400), "true", "false", "TRUE",
            "tru", "\"quoted\"", "'single'", "\"esc \\\" q\"", "\"bad \\n\"", "\"open", "unquoted rest",
            "\"\"", "''", "\"mixed'", "a_b-c.d+e f", "\ud83d\ude00", "  spaced", "\"tail\\", "'it\\'s'",
        };
        Map<String, Read> ops = new LinkedHashMap<>();
        ops.put("int", r -> Integer.toString(r.readInt()));
        ops.put("long", r -> Long.toString(r.readLong()));
        ops.put("double", r -> String.format("%016x", Double.doubleToRawLongBits(r.readDouble())));
        ops.put("float", r -> String.format("%08x", Float.floatToRawIntBits(r.readFloat())));
        ops.put("bool", r -> Boolean.toString(r.readBoolean()));
        ops.put("quoted", r -> "[" + r.readQuotedString() + "]");
        ops.put("unquoted", r -> "[" + r.readUnquotedString() + "]");
        ops.put("string", r -> "[" + r.readString() + "]");
        ops.put("ws_int", r -> { r.skipWhitespace(); return Integer.toString(r.readInt()); });
        for (String input : inputs) {
            for (Map.Entry<String, Read> op : ops.entrySet()) {
                StringReader r = new StringReader(input);
                String out;
                try {
                    out = "ok " + op.getValue().run(r);
                } catch (CommandSyntaxException e) {
                    out = "err " + e.getMessage();
                }
                w.println(op.getKey() + "\t[" + input + "]\t" + out + " @" + r.getCursor());
            }
        }
    }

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
        for (float f : fs) {
            w.println(String.format("f %08x %s", Float.floatToRawIntBits(f), Float.toString(f)));
        }
    }

    interface Writer {
        void write(PrintWriter w) throws Exception;
    }

    static void file(Path dir, String name, Writer body) throws Exception {
        try (PrintWriter w = new PrintWriter(Files.newBufferedWriter(dir.resolve(name), StandardCharsets.UTF_8))) {
            body.write(w);
        }
    }

    public static void main(String[] args) throws Exception {
        Path dir = Path.of(args[0]);
        file(dir, "dispatch.txt", Driver::dispatch);
        file(dir, "suggest.txt", Driver::suggest);
        file(dir, "usage.txt", Driver::usage);
        file(dir, "reader.txt", Driver::reader);
        file(dir, "numbers.txt", Driver::numbers);
    }
}
