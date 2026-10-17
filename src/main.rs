mod block;
mod blockchain;
mod mempool;
mod network;
mod node_config;
mod state;
mod storage;
mod transaction;
mod wallet;

use blockchain::Blockchain;
use mempool::Mempool;
use node_config::NodeConfig;
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::Path;
use transaction::Transaction;
use wallet::Wallet;

fn load_or_create_wallet(path: &str, label: &str) -> Wallet {
    if Path::new(path).exists() {
        print!("Enter password to unlock {label}'s wallet: ");
        io::stdout()
            .flush()
            .expect("Could not flush terminal output");

        let mut password = String::new();
        io::stdin()
            .read_line(&mut password)
            .expect("Could not read wallet password");

        Wallet::load_encrypted(path, password.trim_end().as_bytes()).unwrap_or_else(|error| {
            eprintln!("Could not unlock {label}'s wallet: {error}");
            std::process::exit(1);
        })
    } else {
        print!("Create a password for {label}'s wallet: ");
        io::stdout()
            .flush()
            .expect("Could not flush terminal output");

        let mut password = String::new();
        io::stdin()
            .read_line(&mut password)
            .expect("Could not read wallet password");

        if password.trim().is_empty() {
            eprintln!("Wallet password cannot be empty.");
            std::process::exit(1);
        }

        let wallet = Wallet::generate().unwrap_or_else(|error| {
            eprintln!("Could not generate {label}'s wallet: {error}");
            std::process::exit(1);
        });

        wallet
            .save_encrypted(path, password.trim_end().as_bytes())
            .unwrap_or_else(|error| {
                eprintln!("Could not save {label}'s encrypted wallet: {error}");
                std::process::exit(1);
            });

        wallet
    }
}

fn start_peer_sync(
    peers: Vec<std::net::SocketAddr>,
    chain_id: String,
    chain_path: String,
    chain: std::sync::Arc<std::sync::RwLock<Blockchain>>,
) {
    std::thread::spawn(move || {
        loop {
            for peer in &peers {
                let status = match network::exchange_with_peer(
                    *peer,
                    &network::NetworkMessage::Status(match chain.read() {
                        Ok(guard) => match network::status_for_chain(&chain_id, &guard.chain) {
                            Ok(status) => status,
                            Err(_) => continue,
                        },
                        Err(_) => continue,
                    }),
                ) {
                    Ok(network::NetworkMessage::Status(status)) if status.chain_id == chain_id => {
                        status
                    }
                    Ok(network::NetworkMessage::Status(status)) => {
                        eprintln!("Seed peer {peer} returned unexpected chain ID: {}", status.chain_id);
                        continue;
                    }
                    Err(error) => {
                        eprintln!("Seed peer {peer} status request failed: {error}");
                        continue;
                    }
                    _ => {
                        eprintln!("Seed peer {peer} returned an unexpected status response");
                        continue;
                    }
                };

                let local_height = match chain.read() {
                    Ok(guard) => guard.latest_block().index,
                    Err(_) => continue,
                };
                if status.latest_block <= local_height {
                    continue;
                }

                let mut downloaded = Vec::new();
                let mut height = 0_u64;
                let mut failed = false;
                while height <= status.latest_block {
                    match network::fetch_blocks(*peer, height, network::MAX_BLOCK_BATCH as u32) {
                        Ok(batch) if !batch.is_empty() => {
                            height += batch.len() as u64;
                            downloaded.extend(batch);
                        }
                        _ => {
                            failed = true;
                            break;
                        }
                    }
                }
                if failed
                    || downloaded.last().map(|block| block.hash.as_str())
                        != Some(status.latest_hash.as_str())
                {
                    continue;
                }

                if let Ok(mut guard) = chain.write() {
                    if guard.replace_chain(downloaded).unwrap_or(false) {
                        if let Err(error) = guard.save(&chain_path) {
                            eprintln!("Could not persist synchronized chain: {error}");
                        } else {
                            println!(
                                "Synced chain from {peer}; height {}",
                                guard.latest_block().index
                            );
                        }
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(15));
        }
    });
}

fn run_node_server() {
    let config = NodeConfig::local_development();

    if let Err(error) = config.validate() {
        eprintln!("Invalid node configuration: {error:?}");
        std::process::exit(1);
    }

    let chain_path =
        std::env::var("APRAXUS_CHAIN_PATH").unwrap_or_else(|_| "data/chain-v2.json".to_string());

    let chain = Blockchain::load(&chain_path).unwrap_or_else(|error| {
        eprintln!("Could not load {chain_path}: {error}");
        eprintln!("Run the default mode once to initialize the local chain.");
        std::process::exit(1);
    });

    let chain = std::sync::Arc::new(std::sync::RwLock::new(chain));

    let listener = network::bind_listener(config.listen_addr).unwrap_or_else(|error| {
        eprintln!("Could not bind node listener: {error}");
        std::process::exit(1);
    });

    println!("Apraxus node listening on {}", config.listen_addr);
    println!("Chain ID: {}", config.chain_id);
    println!("Node ID: {}", config.node_id);
    println!("Maximum peers: {}", config.max_peers);

    if !config.seed_peers.is_empty() {
        println!("Configured seed peers: {}", config.seed_peers.len());
        start_peer_sync(
            config.seed_peers.clone(),
            config.chain_id.clone(),
            chain_path.clone(),
            std::sync::Arc::clone(&chain),
        );
    }

    let shutdown = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));

    if let Err(error) = network::serve_forever(
        listener,
        shutdown,
        config.max_peers,
        config.chain_id.clone(),
        chain,
    ) {
        eprintln!("Node server stopped: {error}");
        std::process::exit(1);
    }
}

fn run_sync(address: &str) {
    use std::net::SocketAddr;

    let chain_path =
        std::env::var("APRAXUS_CHAIN_PATH").unwrap_or_else(|_| "data/chain-v2.json".to_string());

    let peer: SocketAddr = address.parse().unwrap_or_else(|error| {
        eprintln!("Invalid peer address: {error}");
        std::process::exit(1);
    });

    let mut chain = Blockchain::load(&chain_path).unwrap_or_else(|error| {
        eprintln!("Could not load local chain: {error}");
        std::process::exit(1);
    });

    let config = NodeConfig::local_development();
    let local_status =
        network::status_for_chain(&config.chain_id, &chain.chain).unwrap_or_else(|error| {
            eprintln!("Could not read local chain status: {error}");
            std::process::exit(1);
        });

    let remote_status = match network::exchange_with_peer(
        peer,
        &network::NetworkMessage::Status(local_status.clone()),
    ) {
        Ok(network::NetworkMessage::Status(status)) => status,
        Ok(_) => {
            eprintln!("Peer returned an unexpected status response.");
            std::process::exit(1);
        }
        Err(error) => {
            eprintln!("Could not contact peer: {error}");
            std::process::exit(1);
        }
    };

    if remote_status.chain_id != local_status.chain_id {
        eprintln!("Sync rejected: chain IDs do not match.");
        std::process::exit(1);
    }

    let remote_genesis = match network::fetch_blocks(peer, 0, 1) {
        Ok(blocks) => blocks.into_iter().next(),
        Err(error) => {
            eprintln!("Could not fetch peer genesis block: {error}");
            std::process::exit(1);
        }
    };

    if remote_genesis.as_ref().map(|block| block.hash.as_str())
        != chain.chain.first().map(|block| block.hash.as_str())
    {
        eprintln!("Sync rejected: genesis blocks do not match.");
        std::process::exit(1);
    }

    if remote_status.latest_block <= local_status.latest_block {
        println!("Local chain is already as high as or higher than the peer.");
        return;
    }

    let mut downloaded = Vec::new();
    let mut next_height = 0_u64;

    while next_height <= remote_status.latest_block {
        let batch = match network::fetch_blocks(peer, next_height, network::MAX_BLOCK_BATCH as u32)
        {
            Ok(blocks) => blocks,
            Err(error) => {
                eprintln!("Block download failed: {error}");
                std::process::exit(1);
            }
        };

        if batch.is_empty() {
            eprintln!("Peer returned an incomplete chain.");
            std::process::exit(1);
        }

        next_height += batch.len() as u64;
        downloaded.extend(batch);
    }

    if downloaded.last().map(|block| block.hash.as_str())
        != Some(remote_status.latest_hash.as_str())
    {
        eprintln!("Sync rejected: downloaded tip does not match peer status.");
        std::process::exit(1);
    }

    match chain.replace_chain(downloaded) {
        Ok(true) => {
            if let Err(error) = chain.save(&chain_path) {
                eprintln!("Could not save synchronized chain: {error}");
                std::process::exit(1);
            }
            println!(
                "Chain synchronized and validated. Latest block: {}",
                chain.latest_block().index
            );
        }
        Ok(false) => println!("No longer valid candidate chain to apply."),
        Err(error) => {
            eprintln!("Remote chain rejected: {error:?}");
            std::process::exit(1);
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();

    if args.len() == 3 && args[1] == "--sync" {
        run_sync(&args[2]);
        return;
    }

    if args.iter().any(|arg| arg == "--node") {
        run_node_server();
        return;
    }

    let chain_path =
        std::env::var("APRAXUS_CHAIN_PATH").unwrap_or_else(|_| "data/chain-v2.json".to_string());

    let alice_wallet = load_or_create_wallet("data/alice.wallet", "Alice");
    let bob_wallet = load_or_create_wallet("data/bob.wallet", "Bob");

    let alice_address = alice_wallet.address();
    let bob_address = bob_wallet.address();

    let mut allocations = BTreeMap::new();
    allocations.insert(alice_address.clone(), 1_000);

    let mut chain = match Blockchain::load(&chain_path) {
        Ok(chain) => {
            println!("Restored saved Apraxus Core Chain v2.");
            chain
        }
        Err(storage::StorageError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
            println!("Creating a new local prototype chain.");
            Blockchain::with_allocations(allocations).unwrap_or_else(|error| {
                eprintln!("Could not initialize genesis allocations: {error:?}");
                std::process::exit(1);
            })
        }
        Err(error) => {
            eprintln!("Could not load blockchain v2: {error}");
            std::process::exit(1);
        }
    };

    println!("\n=== Apraxus Core Chain ===");
    println!("Alice address: {alice_address}");
    println!("Bob address:   {bob_address}");

    let mut mempool = Mempool::default();

    if chain.chain.len() == 1
        && chain.balance_of(&alice_address) == 1_000
        && chain.balance_of(&bob_address) == 0
    {
        let mut tx = Transaction::new(
            alice_address.clone(),
            bob_address.clone(),
            100,
            chain.nonce_of(&alice_address),
        );

        tx.sign(alice_wallet.signing_key());

        if let Err(error) = mempool.submit(tx) {
            eprintln!("Transaction rejected by mempool: {error:?}");
            std::process::exit(1);
        }

        if let Err(error) = chain.produce_block_from_mempool(&mut mempool, 1_000) {
            eprintln!("Block production failed: {error:?}");
            std::process::exit(1);
        }
    }

    println!("Block count: {}", chain.chain.len());
    println!("Alice balance: {}", chain.balance_of(&alice_address));
    println!("Bob balance: {}", chain.balance_of(&bob_address));
    println!("Alice next nonce: {}", chain.nonce_of(&alice_address));
    println!("Chain valid: {}", chain.is_valid());

    if let Err(error) = chain.save(&chain_path) {
        eprintln!("Could not save blockchain: {error}");
        std::process::exit(1);
    }

    println!("Blockchain saved to {chain_path}");
}
