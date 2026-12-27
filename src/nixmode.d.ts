// nixmode API. A program passed to `nixmode exec` is the body of an async
// function: `return` a JSON-serializable value and it is printed as JSON.
// Every call below is synchronous in the host; `await` on it is allowed.
// There is no fetch, no file system and no environment: only `nix`.

/** Channel name: "unstable", "stable" (the newest release), or a release such as "26.05". */
type ChannelName = string;

interface Channel {
  name: string;
  /** Elasticsearch alias on search.nixos.org that serves this channel. */
  alias: string;
  /** nixpkgs commit the search index was built from, if the index name carries it. */
  commit: string | null;
}

interface Package {
  /** Attribute path, as in `nixpkgs#<attr>`. */
  attr: string;
  pname: string;
  version: string;
  description: string | null;
  longDescription: string | null;
  homepage: string[];
  license: string[];
  programs: string[];
  mainProgram: string | null;
  platforms: string[];
  /** Source position in nixpkgs, `path:line`. */
  position: string | null;
}

interface Option {
  name: string;
  /** The option's type as the manual prints it, e.g. "null or boolean". */
  type: string | null;
  /** Nix expression as text, e.g. "false" or "[ ]"; not a JSON value. */
  default: string | null;
  /** Nix expression as text. */
  example: string | null;
  /** Description with HTML removed. */
  description: string;
  /** Module file that declares the option, e.g. "nixos/modules/services/networking/ssh/sshd.nix". */
  declaredBy: string | null;
}

interface Version {
  version: string;
  /** nixpkgs commit that shipped this version. */
  commit: string;
  attrPaths: string[];
  systems: string[];
  /** ISO 8601 date of that commit. */
  date: string;
}

/** Where options come from. "nixos" follows the chosen channel; the others follow their manual's latest build. */
type OptionSource = "nixos" | "home-manager" | "darwin";

interface SearchOptions {
  channel?: ChannelName; // default "unstable"
  limit?: number; // default 20, at most 100
}

declare const nix: {
  /** Channels search.nixos.org currently serves. */
  channels(): Channel[];
  /** Resolve one channel name. Throws on an unknown name. */
  channel(name?: ChannelName): Channel;

  packages: {
    /** Ranked search over attribute path, pname, programs and description. */
    search(query: string, opts?: SearchOptions): Package[];
    /**
     * Exact attribute path, e.g. "python314Packages.numpy".
     * Null when search.nixos.org does not index it. A package can exist in
     * nixpkgs and still be null: python3Packages is not indexed, and which
     * python<version>Packages sets are indexed differs by channel. Search the
     * bare name ("numpy") to find the indexed path.
     */
    get(attr: string, opts?: { channel?: ChannelName }): Package | null;
  };

  /** Module options of NixOS (default), Home Manager or nix-darwin. */
  options: {
    /** Ranked: exact name, name prefix, name substring, then description. */
    search(query: string, opts?: SearchOptions & { source?: OptionSource }): Option[];
    /** Exact option name, e.g. "services.openssh.enable". Null when absent. */
    get(name: string, opts?: { source?: OptionSource; channel?: ChannelName }): Option | null;
  };

  /** Version history from NixHub, newest first. Empty when the package is unknown. */
  versions(pname: string): Version[];
};
