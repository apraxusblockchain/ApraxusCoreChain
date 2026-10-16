#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transaction {
    pub sender: String,
    pub recipient: String,
    pub amount: u128,
    pub nonce: u64,
}

impl Transaction {
    pub fn new(
        sender: String,
        recipient: String,
        amount: u128,
        nonce: u64,
    ) -> Self {
        Self {
            sender,
            recipient,
            amount,
            nonce,
        }
    }
}
