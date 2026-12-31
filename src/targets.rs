//! Parses the device list. `parseTarget` in ui/core.js follows the same rules.

/// Splits `host` or `host:port`. A bad address or port is an error, never a silent default.
pub fn parse_target(item: &str) -> Result<(String, Option<u16>), String> {
    let clean = item.trim();
    let clean = clean.strip_prefix("https://").or_else(|| clean.strip_prefix("http://")).unwrap_or(clean).trim_end_matches('/');
    let (host, port) = match clean.split_once(':') {
        Some((host, port)) => (host, Some(parse_port(port)?)),
        None => (clean, None),
    };
    let numeric = host.chars().all(|c| c.is_ascii_digit() || c == '.');
    let valid = if numeric {
        host.parse::<std::net::Ipv4Addr>().is_ok()
    } else {
        host.len() <= 253
            && host.split('.').all(|label| !label.is_empty() && !label.starts_with('-') && !label.ends_with('-') && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
    };
    if !valid {
        return Err(format!("Invalid address '{}'", item.trim()));
    }
    Ok((host.to_string(), port))
}

pub fn parse_port(text: &str) -> Result<u16, String> {
    let text = text.trim();
    match text.parse::<u16>() {
        Ok(port) if port > 0 && text.chars().all(|c| c.is_ascii_digit()) => Ok(port),
        _ => Err(format!("Invalid port '{}'", text)),
    }
}

/// Reads one target per line and drops repeats of the same host and port.
/// With `bundle_ports`, every host becomes one target per port.
pub fn expand_targets(raw: &str, default_port: &str, bundle_ports: Option<&[u16]>) -> Result<Vec<String>, String> {
    let mut seen = std::collections::HashSet::new();
    let mut targets = Vec::new();
    for line in raw.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (host, port) = parse_target(line)?;
        let items: Vec<(String, String)> = match bundle_ports {
            Some(ports) => ports.iter().map(|p| (format!("{}:{}", host, p), p.to_string())).collect(),
            None => match port {
                Some(p) => vec![(format!("{}:{}", host, p), p.to_string())],
                None => vec![(host.clone(), default_port.trim().to_string())],
            },
        };
        for (item, effective_port) in items {
            if seen.insert((host.to_ascii_lowercase(), effective_port)) {
                targets.push(item);
            }
        }
    }
    Ok(targets)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_are_parsed_strictly() {
        assert_eq!(parse_target("10.0.0.1:9443"), Ok(("10.0.0.1".into(), Some(9443))));
        assert_eq!(parse_target("https://10.0.0.1/"), Ok(("10.0.0.1".into(), None)));
        assert_eq!(parse_target("router-1.site.local:8443"), Ok(("router-1.site.local".into(), Some(8443))));
        for bad in ["10.0.0.1:", "10.0.0.1:99999", "10.0.0.1:0", "10.0.0.1:+443", "", "a b", "<img>", "10.0.0", "10.0.0.256", "10.0.0.1.2", "1234", "a..b", "-a"] {
            assert!(parse_target(bad).is_err(), "{}", bad);
        }
    }

    #[test]
    fn repeated_devices_run_once() {
        let list = |raw, ports: Option<&[u16]>| expand_targets(raw, "443", ports);
        assert_eq!(list("10.0.0.1\n10.0.0.1:443\n\n 10.0.0.1:8443 \n10.0.0.2", None).unwrap(), ["10.0.0.1", "10.0.0.1:8443", "10.0.0.2"]);
        assert_eq!(list("10.0.0.1:443\n10.0.0.1", Some(&[1, 2])).unwrap(), ["10.0.0.1:1", "10.0.0.1:2"]);
        assert!(list("10.0.0.1\nbroken value", None).unwrap_err().contains("broken value"));
    }
}
