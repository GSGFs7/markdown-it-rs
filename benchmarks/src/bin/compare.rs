use std::hint::black_box;
use std::time::Instant;
use std::{env, fs};

fn main() {
    let mut args = env::args().skip(1);
    let engine = args.next().unwrap();
    let warmup: u128 = args.next().unwrap().parse().unwrap();
    let samples: usize = args.next().unwrap().parse().unwrap();
    let inputs: Vec<_> = args.map(|p| fs::read_to_string(p).unwrap()).collect();
    match engine.as_str() {
        "markdown-it-rs" => {
            let mut md = markdown_it::MarkdownIt::empty();
            markdown_it::plugins::cmark::add(&mut md);
            markdown_it::plugins::html::add(&mut md);
            run(&inputs, warmup, samples, |s| md.render(s));
        }
        "pulldown-cmark" => run(&inputs, warmup, samples, |s| {
            let mut out = String::new();
            pulldown_cmark::html::push_html(&mut out, pulldown_cmark::Parser::new(s));
            out
        }),
        "comrak" => {
            let mut options = comrak::Options::default();
            options.render.r#unsafe = true;
            run(&inputs, warmup, samples, |s| {
                comrak::markdown_to_html(s, &options)
            });
        }
        "markdown-rs" => {
            let mut options = markdown::Options::default();
            options.compile.allow_dangerous_html = true;
            run(&inputs, warmup, samples, |s| {
                markdown::to_html_with_options(s, &options).unwrap()
            });
        }
        _ => panic!("unknown engine"),
    }
}

fn run(inputs: &[String], warmup: u128, samples: usize, render: impl Fn(&str) -> String) {
    for (i, input) in inputs.iter().enumerate() {
        let html = render(input);
        assert!(!html.is_empty() && html == render(input));
        fs::write(format!("{i}.html"), html).unwrap();
    }
    let pass = || {
        for input in inputs {
            black_box(render(black_box(input)));
        }
    };
    let start = Instant::now();
    while start.elapsed().as_millis() < warmup {
        pass();
    }
    let mut times = Vec::with_capacity(samples);
    for _ in 0..samples {
        let start = Instant::now();
        let mut count = 0;
        loop {
            pass();
            count += 1;
            let elapsed = start.elapsed();
            if elapsed.as_millis() >= 30 {
                times.push(elapsed.as_nanos() / count);
                break;
            }
        }
    }
    println!("{times:?}");
}
