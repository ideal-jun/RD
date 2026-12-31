use std::ops::Range;

// Local vocabulary, in suggestion order. Keep common commands ahead of less
// frequent matches (e.g. GET before GEOADD). This is not a permission list.
const COMMANDS: &str = "
GET SET DEL SCAN HGET HGETALL HSET MGET MSET PING INFO TTL TYPE EXISTS EXPIRE
DBSIZE KEYS INCR DECR LRANGE LPUSH RPUSH SMEMBERS SADD ZRANGE ZADD XRANGE XADD
JSON.GET JSON.SET
ACL APPEND ASKING AUTH BGREWRITEAOF BGSAVE BITCOUNT BITFIELD BITFIELD_RO BITOP
BITPOS BLMOVE BLMPOP BLPOP BRPOP BRPOPLPUSH BZMPOP BZPOPMAX BZPOPMIN
CLIENT CLUSTER COMMAND CONFIG COPY DECRBY DELEX DISCARD DUMP ECHO EVAL EVALSHA
EVALSHA_RO EVAL_RO EXEC EXPIREAT EXPIRETIME FAILOVER FCALL FCALL_RO FLUSHDB
FLUSHALL FUNCTION GETRANGE GETBIT GETEX GETDEL GETSET GEOADD GEODIST GEOHASH
GEOPOS GEORADIUS GEORADIUSBYMEMBER GEORADIUSBYMEMBER_RO GEORADIUS_RO GEOSEARCH
GEOSEARCHSTORE HDEL HELLO HEXISTS HEXPIRE HEXPIREAT HEXPIRETIME HGETDEL HGETEX
HINCRBY HINCRBYFLOAT HKEYS HLEN HMGET HMSET HPERSIST HPEXPIRE HPEXPIREAT
HPEXPIRETIME HPTTL HRANDFIELD HSCAN HSETEX HSETNX HSTRLEN HTTL HVALS
INCRBY INCRBYFLOAT INCREX JSON.TYPE JSON.DEL JSON.MGET JSON.MSET JSON.MERGE
JSON.ARRAPPEND JSON.ARRINDEX JSON.ARRINSERT JSON.ARRLEN JSON.ARRPOP JSON.ARRTRIM
JSON.CLEAR JSON.DEBUG JSON.FORGET JSON.NUMINCRBY JSON.NUMMULTBY JSON.NUMPOWBY
JSON.OBJKEYS JSON.OBJLEN JSON.RESP JSON.STRAPPEND JSON.STRLEN JSON.TOGGLE
LASTSAVE LATENCY LCS LINDEX LINSERT LLEN LMOVE LMPOP LOLWUT LPOP LPOS LPUSHX
LREM LSET LTRIM MEMORY MIGRATE MODULE MONITOR MOVE MSETEX MSETNX MULTI OBJECT
PERSIST PEXPIRE PEXPIREAT PEXPIRETIME PFADD PFCOUNT PFMERGE PSETEX PSUBSCRIBE
PTTL PUBLISH PUBSUB PUNSUBSCRIBE QUIT RANDOMKEY READONLY READWRITE RENAME
RENAMENX REPLICAOF RESET RESTORE ROLE RPOP RPOPLPUSH RPUSHX SAVE SCARD SCRIPT
SDIFF SDIFFCARD SDIFFSTORE SELECT SETEX SETNX SETBIT SETRANGE SHUTDOWN SINTER
SINTERCARD SINTERSTORE SISMEMBER SLAVEOF SLOWLOG SMISMEMBER SMOVE SORT SORT_RO
SPOP SPUBLISH SRANDMEMBER SREM SSCAN SSUBSCRIBE STRLEN SUBSCRIBE SUBSTR SUNION
SUNIONCARD SUNIONSTORE SUNSUBSCRIBE SWAPDB TIME TOUCH UNLINK UNSUBSCRIBE UNWATCH
WAIT WAITAOF WATCH XACK XACKDEL XAUTOCLAIM XCLAIM XDEL XDELEX XGROUP XINFO XLEN
XPENDING XREAD XREADGROUP XREVRANGE XSETID XTRIM ZCARD ZCOUNT ZDIFF ZDIFFSTORE
ZINCRBY ZINTER ZINTERCARD ZINTERSTORE ZLEXCOUNT ZMPOP ZMSCORE ZPOPMAX ZPOPMIN
ZRANDMEMBER ZRANGEBYLEX ZRANGEBYSCORE ZRANGESTORE ZRANK ZREM ZREMRANGEBYLEX
ZREMRANGEBYRANK ZREMRANGEBYSCORE ZREVRANGE ZREVRANGEBYLEX ZREVRANGEBYSCORE
ZREVRANK ZSCAN ZSCORE ZUNION ZUNIONSTORE";

fn subcommands(command: &str) -> Option<&'static str> {
    Some(match command.to_ascii_uppercase().as_str() {
        "ACL" => "LIST USERS WHOAMI CAT GETUSER SETUSER DELUSER DRYRUN GENPASS LOAD LOG SAVE HELP",
        "CLIENT" => {
            "LIST INFO ID GETNAME SETNAME GETREDIR CACHING KILL NO-EVICT NO-TOUCH
             PAUSE REPLY SETINFO TRACKING TRACKINGINFO UNBLOCK UNPAUSE HELP"
        }
        "CLUSTER" => {
            "INFO NODES SLOTS SHARDS KEYSLOT LINKS MYID MYSHARDID REPLICAS COUNTKEYSINSLOT GETKEYSINSLOT
             ADDSLOTS ADDSLOTSRANGE BUMPEPOCH COUNT-FAILURE-REPORTS DELSLOTS DELSLOTSRANGE
             FAILOVER FLUSHSLOTS FORGET MEET REPLICATE RESET SAVECONFIG
             SET-CONFIG-EPOCH SETSLOT SLAVES HELP"
        }
        "COMMAND" => "LIST INFO COUNT DOCS GETKEYS GETKEYSANDFLAGS HELP",
        "CONFIG" => "GET SET RESETSTAT REWRITE HELP",
        "FUNCTION" => "LIST STATS LOAD DELETE DUMP FLUSH KILL RESTORE HELP",
        "LATENCY" => "LATEST HISTORY HISTOGRAM DOCTOR GRAPH RESET HELP",
        "MEMORY" => "USAGE STATS DOCTOR MALLOC-STATS PURGE HELP",
        "MODULE" => "LIST LOAD LOADEX UNLOAD HELP",
        "OBJECT" => "ENCODING IDLETIME FREQ REFCOUNT HELP",
        "PUBSUB" => "CHANNELS NUMPAT NUMSUB SHARDCHANNELS SHARDNUMSUB HELP",
        "SCRIPT" => "LOAD EXISTS FLUSH KILL DEBUG HELP",
        "SLOWLOG" => "GET LEN RESET HELP",
        "XGROUP" => "CREATE CREATECONSUMER DELCONSUMER DESTROY SETID HELP",
        "XINFO" => "STREAM GROUPS CONSUMERS HELP",
        _ => return None,
    })
}

/// Only the replaced token belongs to a completion. Never retain the arguments
/// (which may contain credentials), or reparse/requote them while cycling.
pub struct Completion {
    span: Range<usize>,
    prefix: String,
    space: bool,
    pub choices: Vec<String>,
    pub index: usize,
}

impl Completion {
    // Learning uses only its own command set and simulated keys.
    pub fn for_prompt(line: &str, choices: Vec<String>) -> Option<Self> {
        if choices.is_empty() {
            return None;
        }
        let prefix = line.rsplit(char::is_whitespace).next()?;
        Some(Self {
            span: line.len() - prefix.len()..line.len(),
            prefix: prefix.into(),
            space: choices.len() == 1,
            choices,
            index: 0,
        })
    }

    pub fn new(line: &str, caret: usize) -> Option<Self> {
        let before = line.get(..caret)?;
        let after = &line[caret..];
        if !after.is_empty() && !after.starts_with(char::is_whitespace) {
            return None;
        }
        let prefix = before.rsplit(char::is_whitespace).next()?;
        let start = caret - prefix.len();
        let mut words = before[..start].split_whitespace();
        let vocabulary = match (words.next(), words.next()) {
            (None, _) if !prefix.is_empty() => COMMANDS,
            (Some(command), None) => subcommands(command)?,
            _ => return None,
        };
        let upper = prefix.to_ascii_uppercase();
        let choices: Vec<_> = vocabulary
            .split_ascii_whitespace()
            .filter(|word| word.starts_with(&upper))
            .map(str::to_owned)
            .collect();
        if choices.is_empty() {
            return None;
        }
        Some(Self {
            span: start..caret,
            prefix: prefix.to_string(),
            space: after.is_empty(),
            choices,
            index: 0,
        })
    }

    pub fn with_keys(line: &str, caret: usize, keys: &[Vec<u8>]) -> Option<Self> {
        if let Some(completion) = Self::new(line, caret) {
            return Some(completion);
        }
        let before = line.get(..caret)?.trim_start();
        let after = &line[caret..];
        if !after.is_empty() && !after.starts_with(char::is_whitespace) {
            return None;
        }
        let (verb, prefix) = before.split_once(char::is_whitespace)?;
        let prefix = prefix.trim_start();
        if prefix.contains(char::is_whitespace)
            || !matches!(
                verb.to_ascii_uppercase().as_str(),
                "GET"
                    | "SET"
                    | "MGET"
                    | "DEL"
                    | "UNLINK"
                    | "EXPIRE"
                    | "PEXPIRE"
                    | "TTL"
                    | "PTTL"
                    | "TYPE"
                    | "EXISTS"
                    | "PERSIST"
                    | "STRLEN"
                    | "INCR"
                    | "DECR"
                    | "GETRANGE"
                    | "HGET"
                    | "HGETALL"
                    | "HSET"
                    | "HDEL"
                    | "HKEYS"
                    | "HVALS"
                    | "HSCAN"
                    | "HLEN"
                    | "HMGET"
                    | "SADD"
                    | "SCARD"
                    | "SMEMBERS"
                    | "SISMEMBER"
                    | "SSCAN"
                    | "SREM"
                    | "LLEN"
                    | "LINDEX"
                    | "LRANGE"
                    | "LPUSH"
                    | "RPUSH"
                    | "LSET"
                    | "ZRANGE"
                    | "ZREVRANGE"
                    | "ZADD"
                    | "ZSCORE"
                    | "ZCARD"
                    | "ZSCAN"
                    | "XLEN"
                    | "XRANGE"
                    | "XREVRANGE"
                    | "XADD"
                    | "JSON.GET"
                    | "JSON.SET"
                    | "JSON.TYPE"
                    | "JSON.DEL"
            )
        {
            return None;
        }
        let choices = keys
            .iter()
            .filter(|b| b.len() <= 4096)
            .filter_map(|b| std::str::from_utf8(b).ok())
            .filter(|key| key.starts_with(prefix) && !key.chars().any(char::is_control))
            .filter_map(|key| shlex::try_quote(key).ok().map(|s| s.into_owned()))
            .take(100)
            .collect::<Vec<_>>();
        if choices.is_empty() {
            return None;
        }
        Some(Self {
            span: caret - prefix.len()..caret,
            prefix: prefix.into(),
            space: after.is_empty(),
            choices,
            index: 0,
        })
    }

    pub fn current(&self, line: &str, selection: Range<usize>) -> bool {
        selection.is_empty()
            && selection.start == self.span.end
            && line
                .get(self.span.clone())
                .is_some_and(|text| text.trim_end() == self.choices[self.index])
    }

    pub fn choose(&mut self, index: usize) -> (Range<usize>, String) {
        let old = self.span.clone();
        self.index = index;
        let mut word = self.choices[index].to_string();
        if self.space {
            word.push(' ');
        }
        self.span.end = self.span.start + word.len();
        (old, word)
    }

    pub fn step(&mut self, reverse: bool) -> (Range<usize>, String) {
        let n = self.choices.len();
        self.choose((self.index + if reverse { n - 1 } else { 1 }) % n)
    }

    pub fn cancel(self) -> (Range<usize>, String) {
        (self.span, self.prefix)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn learning_cycles_only_local_choices_and_restores_the_original_token() {
        let mut lab = desk_learning::Course::new(Default::default());
        let mut line = "help hg".to_owned();
        let mut cycle = Completion::for_prompt(&line, lab.choices(&line)).unwrap();
        let (range, text) = cycle.choose(0);
        line.replace_range(range, &text);
        assert_eq!(line, "help HGET");
        assert!(cycle.current(&line, line.len()..line.len()));
        let (range, text) = cycle.step(false);
        line.replace_range(range, &text);
        assert_eq!(line, "help HGETALL");
        let (range, text) = cycle.cancel();
        line.replace_range(range, &text);
        assert_eq!(line, "help hg");
        assert!(Completion::for_prompt("CONFIG", lab.choices("CONFIG")).is_none());
    }

    #[test]
    fn prefers_common_commands_and_completes_case_insensitively() {
        for (line, expected) in [
            ("pi", "PING "),
            ("ge", "GET "),
            ("se", "SET "),
            ("Hg", "HGET "),
            ("jSon.g", "JSON.GET "),
            ("sloWlog g", "GET "),
            ("CLIENT ", "LIST "),
            ("config   re", "RESETSTAT "),
        ] {
            let mut active = Completion::new(line, line.len()).unwrap();
            assert_eq!(active.choose(0).1, expected);
        }
    }

    #[test]
    fn cycling_wraps_in_both_directions_and_escape_restores_original_prefix() {
        let mut line = "  Hg".to_string();
        let mut active = Completion::new(&line, line.len()).unwrap();
        let (span, word) = active.choose(0);
        line.replace_range(span, &word);
        assert_eq!(line, "  HGET ");
        for reverse in [false, true, true, false] {
            let (span, word) = active.step(reverse);
            line.replace_range(span, &word);
            assert!(active.current(&line, line.len()..line.len()));
        }
        assert_eq!(line, "  HGET ");
        assert!(!active.current(&line, 2..2));
        assert!(!active.current(&line, 2..line.len()));
        assert!(!active.current("  HSET ", line.len()..line.len()));
        let (span, word) = active.cancel();
        line.replace_range(span, &word);
        assert_eq!(line, "  Hg");
    }

    #[test]
    fn existing_quoted_arguments_and_whitespace_are_untouched() {
        let mut line = r#"  hge   "用户 甲"  name"#.to_owned();
        let mut active = Completion::new(&line, 5).unwrap();
        let (span, word) = active.choose(0);
        line.replace_range(span, &word);
        assert_eq!(line, r#"  HGET   "用户 甲"  name"#);
        let (span, word) = active.step(false);
        line.replace_range(span, &word);
        assert_eq!(line, r#"  HGETALL   "用户 甲"  name"#);
    }

    #[test]
    fn skips_arguments_partial_tokens_and_unknown_commands() {
        for line in [
            "",
            "   ",
            "unknown",
            "GET ge",
            "SET key se",
            "CONFIG GET se",
            "命令",
        ] {
            assert!(Completion::new(line, line.len()).is_none());
        }
        assert!(Completion::new("getrange", 3).is_none());
        assert!(Completion::new("中文", 1).is_none());
    }

    #[test]
    fn keys_preserve_arguments_case_and_unusual_names() {
        let keys = vec![
            b"demo:My key's".to_vec(),
            b"Demo:x".to_vec(),
            vec![0xff],
            b"demo:bad\n".to_vec(),
        ];
        let mut line = "HGET demo field".to_string();
        let mut comp = Completion::with_keys(&line, 9, &keys).unwrap();
        assert_eq!(comp.choices.len(), 1);
        let (span, word) = comp.choose(0);
        line.replace_range(span, &word);
        assert_eq!(
            desk_session::parse(&line).unwrap(),
            ["HGET", "demo:My key's", "field"]
        );
        assert!(Completion::with_keys("AUTH demo", 9, &keys).is_none());
        assert!(Completion::with_keys("SET k demo", 10, &keys).is_none());
    }
    #[test]
    fn suggestions_are_unique() {
        fn check(vocabulary: &str) {
            let mut seen = std::collections::HashSet::new();
            for name in vocabulary.split_ascii_whitespace() {
                assert!(seen.insert(name), "{name}");
            }
        }
        check(COMMANDS);
        for command in COMMANDS.split_ascii_whitespace() {
            if let Some(words) = subcommands(command) {
                check(words);
            }
        }
    }
}
