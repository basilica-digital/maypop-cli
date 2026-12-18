use super::*;

#[derive(Subcommand)]
pub(crate) enum McpCommands {
    /// List MCP servers connected to your account
    List {
        /// Print the API response as JSON
        #[arg(long)]
        json: bool,
    },
    /// Connect a custom MCP server to your account
    Connect {
        /// Account-local name for the server
        name: String,
        /// HTTPS MCP endpoint
        url: String,
        /// Read an HTTP header from an environment variable (HEADER=ENV_VAR)
        #[arg(long = "header-env", value_name = "HEADER=ENV_VAR")]
        header_env: Vec<String>,
    },
    /// Disconnect an MCP server from your account
    Disconnect {
        /// Integration ID or unique name
        integration: String,
    },
    /// Show live tool documentation and input schemas
    #[command(visible_alias = "docs")]
    Tools {
        /// Integration ID or unique name
        integration: String,
        /// Test through the current app's linked integration
        #[arg(long)]
        app: bool,
        /// Print the unmodified MCP tool-list result as JSON
        #[arg(long)]
        json: bool,
    },
    /// Invoke a tool and print its raw MCP result
    Call {
        /// Integration ID or unique name
        integration: String,
        /// Tool name from `maypop mcp tools`
        tool: String,
        /// JSON object matching the tool's input schema
        #[arg(long, default_value = "{}", value_name = "JSON")]
        arguments: String,
        /// Test through the current app's linked integration
        #[arg(long)]
        app: bool,
    },
    /// List MCP servers linked to the current app
    Linked {
        /// Print the API response as JSON
        #[arg(long)]
        json: bool,
    },
    /// Give the current app access to one of your MCP servers
    Link {
        /// Integration ID or unique name
        integration: String,
    },
    /// Remove the current app's access to an MCP server
    Unlink {
        /// Integration ID or unique name
        integration: String,
    },
}
