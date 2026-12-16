// Implements the API in nixmode.d.ts on top of the host function
// __http(method, url, body?) -> string | null (null on HTTP 404), and
// __options(source, "get" | "search", arg, limit?) -> JSON over the indexed manuals.
"use strict";
const nix = (() => {
  const http = globalThis.__http;
  const indexed = globalThis.__options;
  delete globalThis.__http;
  delete globalThis.__options;

  const ES = "https://search.nixos.org/backend";
  const es = (path, body) => JSON.parse(http("POST", `${ES}/${path}`, JSON.stringify(body)));
  const clampLimit = (n) => Math.min(Math.max(Math.trunc(n ?? 20), 1), 100);

  let aliases;
  const resolved = {};

  function candidates() {
    if (aliases) return aliases;
    aliases = {};
    for (const { alias, index } of JSON.parse(http("GET", `${ES}/_cat/aliases?format=json`))) {
      const m = /^latest-(\d+)-nixos-(unstable|\d+\.\d+)$/.exec(alias);
      if (m) (aliases[m[2]] ??= []).push({ gen: +m[1], alias, index });
    }
    for (const list of Object.values(aliases)) list.sort((a, b) => b.gen - a.gen);
    return aliases;
  }

  function releaseNames() {
    return Object.keys(candidates())
      .filter((n) => n !== "unstable")
      .sort((a, b) => parseFloat(b) - parseFloat(a));
  }

  function channel(name = "unstable") {
    if (name === "stable") name = releaseNames()[0];
    if (resolved[name]) return resolved[name];
    const list = candidates()[name];
    if (!list) {
      throw new Error(`unknown channel "${name}"; known: unstable, stable, ${releaseNames().join(", ")}`);
    }
    // A new generation's alias can appear before its index is filled.
    const live = list.find((c) => es(`${c.alias}/_count`, { query: { match_all: {} } }).count > 0);
    if (!live) throw new Error(`channel "${name}" has no populated index`);
    const sha = /-([0-9a-f]{40})$/.exec(live.index);
    return (resolved[name] = { name, alias: live.alias, commit: sha ? sha[1] : null });
  }

  function channels() {
    return ["unstable", ...releaseNames()].map((n) => channel(n));
  }

  const arr = (v) => (v == null ? [] : Array.isArray(v) ? v : [v]);
  const toPackage = (s) => ({
    attr: s.package_attr_name,
    pname: s.package_pname,
    version: s.package_pversion,
    description: s.package_description ?? null,
    longDescription: s.package_longDescription ?? null,
    homepage: arr(s.package_homepage),
    license: arr(s.package_license_set),
    programs: arr(s.package_programs),
    mainProgram: s.package_mainProgram ?? null,
    platforms: arr(s.package_platforms),
    position: s.package_position ?? null,
  });

  const ENTITIES = { "&lt;": "<", "&gt;": ">", "&quot;": '"', "&#39;": "'", "&amp;": "&" };
  const stripHtml = (s) =>
    s == null ? s : s.replace(/<[^>]+>/g, "").replace(/&(lt|gt|quot|#39|amp);/g, (e) => ENTITIES[e]).trim();
  const toOption = (s) => ({
    name: s.option_name,
    type: s.option_type ?? null,
    default: stripHtml(s.option_default) ?? null,
    example: stripHtml(s.option_example) ?? null,
    description: stripHtml(s.option_description) ?? "",
    declaredBy: s.option_source ?? null,
  });

  function search(type, query, opts, should, convert) {
    const q = String(query).trim();
    if (!q) throw new Error("query must not be empty");
    const words = q.toLowerCase().replace(/[*?]/g, "");
    const body = {
      size: clampLimit(opts?.limit),
      query: {
        bool: {
          filter: [{ term: { type } }],
          must: { dis_max: { tie_breaker: 0.7, queries: should(q, words) } },
        },
      },
    };
    return es(`${channel(opts?.channel).alias}/_search`, body).hits.hits.map((h) => convert(h._source));
  }

  function get(type, field, value, opts, convert) {
    const body = { size: 1, query: { bool: { filter: [{ term: { type } }, { term: { [field]: value } }] } } };
    const hit = es(`${channel(opts?.channel).alias}/_search`, body).hits.hits[0];
    return hit ? convert(hit._source) : null;
  }

  const packages = {
    search: (query, opts) =>
      search(
        "package",
        query,
        opts,
        (q, w) => [
          { term: { package_attr_name: { value: q, boost: 1000 } } },
          { term: { package_pname: { value: w, boost: 500 } } },
          {
            multi_match: {
              type: "cross_fields",
              query: w,
              operator: "and",
              fields: ["package_attr_name^9", "package_programs^9", "package_pname^6", "package_description^1.3"],
            },
          },
          { wildcard: { package_attr_name: { value: `*${w}*`, case_insensitive: true } } },
        ],
        toPackage,
      ),
    get: (attr, opts) => get("package", "package_attr_name", attr, opts, toPackage),
  };

  const nixosOptions = {
    search: (query, opts) =>
      search(
        "option",
        query,
        opts,
        (q, w) => [
          { term: { option_name: { value: q, boost: 1000 } } },
          { prefix: { option_name: { value: w, boost: 100, case_insensitive: true } } },
          { wildcard: { option_name: { value: `*${w}*`, boost: 10, case_insensitive: true } } },
          { match: { option_description: { query: w, operator: "and" } } },
        ],
        toOption,
      ),
    get: (name, opts) => get("option", "option_name", name, opts, toOption),
  };

  const options = {
    search(query, opts) {
      const source = opts?.source ?? "nixos";
      if (source === "nixos") return nixosOptions.search(query, opts);
      if (!String(query).trim()) throw new Error("query must not be empty");
      return JSON.parse(indexed(source, "search", String(query), clampLimit(opts?.limit)));
    },
    get(name, opts) {
      const source = opts?.source ?? "nixos";
      if (source === "nixos") return nixosOptions.get(name, opts);
      return JSON.parse(indexed(source, "get", String(name)));
    },
  };

  function versions(pname) {
    const raw = http("GET", `https://search.devbox.sh/v1/pkg?name=${encodeURIComponent(pname)}`);
    if (raw == null) return [];
    return JSON.parse(raw).map((r) => {
      const systems = Object.values(r.systems ?? {});
      return {
        version: r.version,
        commit: r.commit_hash,
        attrPaths: [...new Set(systems.flatMap((s) => s.attr_paths ?? []))],
        systems: systems.map((s) => s.system),
        date: new Date(r.last_updated * 1000).toISOString().slice(0, 10),
      };
    });
  }

  // An unknown name throws with the names that exist, so a guessed call
  // corrects itself in one step.
  const guard = (path, obj) =>
    new Proxy(Object.freeze(obj), {
      get(target, key) {
        if (typeof key === "symbol" || key in target || key === "then" || key === "toJSON") return target[key];
        const known = Object.keys(target).join(", ");
        throw new TypeError(`${path}.${key} does not exist; ${path} has: ${known}. Run \`nixmode types\` for the API.`);
      },
    });
  return guard("nix", {
    channels,
    channel,
    packages: guard("nix.packages", packages),
    options: guard("nix.options", options),
    versions,
  });
})();
