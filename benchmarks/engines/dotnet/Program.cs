using Markdig;
using System.Diagnostics;
using System.Text.Json;

var warmup = int.Parse(args[1]);
var times = new double[int.Parse(args[2])];
var inputs = args.Skip(3).Select(File.ReadAllText).ToArray();
var pipeline = new MarkdownPipelineBuilder().Build();
string Render(string source) => Markdown.ToHtml(source, pipeline);
for (int i = 0; i < inputs.Length; i++)
{
    var html = Render(inputs[i]);
    if (html.Length == 0 || html != Render(inputs[i]))
        throw new Exception($"Unstable output for {args[i + 3]}");
    File.WriteAllText($"{i}.html", html);
}

long sink = 0;
void Pass()
{
    foreach (var input in inputs) sink += Render(input).Length;
}
var watch = Stopwatch.StartNew();
while (watch.ElapsedMilliseconds < warmup) Pass();
for (int i = 0; i < times.Length; i++)
{
    watch.Restart();
    int count = 0;
    do
    {
        Pass();
        count++;
    } while (watch.ElapsedMilliseconds < 30);
    times[i] = watch.Elapsed.TotalNanoseconds / count;
}
GC.KeepAlive(sink);
Console.WriteLine(JsonSerializer.Serialize(times));
