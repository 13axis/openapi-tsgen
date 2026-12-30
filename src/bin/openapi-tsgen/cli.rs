use std::path::PathBuf;

use clap::{ArgAction, Parser};

#[derive(Debug, Parser)]
#[command(
    name = "openapi-tsgen",
    version,
    about = "Generate TypeScript types from an OpenAPI 3.x JSON spec"
)]
pub struct Cli {
    /// The spec as JSON; `-` reads stdin
    #[arg(value_name = "SPEC")]
    pub spec: PathBuf,

    /// Write the types here instead of stdout; left untouched when unchanged
    #[arg(short, long, value_name = "FILE")]
    pub output: Option<PathBuf>,

    /// Make properties with a `default` required (openapi-typescript `defaultNonNullable`)
    #[arg(long, value_name = "BOOL", default_value_t = true, action = ArgAction::Set)]
    pub default_non_nullable: bool,

    /// Leave out the `Routes` map, for output identical to openapi-typescript's
    #[arg(long)]
    pub no_routes: bool,

    /// Leave out the "auto-generated" comment at the top of the output
    #[arg(long)]
    pub no_banner: bool,

    /// Write the types without the banner, comments (except `@deprecated`), line breaks or
    /// unneeded spaces
    #[arg(long)]
    pub minify: bool,

    /// Write object types that repeat once, as `type S1 = {...}`, and refer to them
    #[arg(long)]
    pub shared_shapes: bool,

    /// Exit 1 if the output file is not what this run would write (needs --output)
    #[arg(long, requires = "output")]
    pub check: bool,
}

pub fn parse() -> Cli {
    Cli::parse()
}
