#![no_std]
//! Userspace plumbing shared by the three experiments.

use cos_sdk::*;

pub fn bank(root: &mut SpawnFacetClient) -> Result<SpaceBankControlClient, IpcError> {
    Ok(SpaceBankControlClient::from_cap(
        root.sub_bank(2 * 1024 * 1024, 128)?,
    ))
}

pub fn spawn_in(bank: &mut SpaceBankControlClient) -> Result<SpawnFacetClient, IpcError> {
    Ok(SpawnFacetClient::from_cap(bank.spawn_facet()?))
}

pub fn owner(control: CapHandle) -> Result<OwnerFacetClient, IpcError> {
    Ok(OwnerFacetClient::from_cap(
        ObjectControlClient::from_cap(control).owner_facet()?,
    ))
}

pub fn require(condition: bool) -> Result<(), IpcError> {
    condition.then_some(()).ok_or(IpcError::Internal)
}

/// Each schema has a fixed number of roles. Minting the same config twice
/// grants access to the same role. Only the owner chooses the config.
pub struct Interface {
    pub schema: SchemaHash,
    pub roles: u64,
    pub grant: bool,
}

struct Owner(&'static [Interface]);

impl OwnerFacet for Owner {
    fn mint_facet(&mut self, schema: SchemaHash, config: u64) -> Result<CapHandle, IpcError> {
        let mut base = OWNER_FACET_BADGE + 1;
        for interface in self.0 {
            if interface.schema == schema {
                if config >= interface.roles {
                    return Err(IpcError::InvalidArg);
                }
                return mint_facet(self_info().self_endpoint, base + config, interface.grant);
            }
            base += interface.roles;
        }
        Err(IpcError::InterfaceMismatch)
    }

    fn interface_count(&mut self) -> Result<u32, IpcError> {
        Ok(self.0.len() as u32)
    }

    fn interface_at(&mut self, index: u32) -> Result<SchemaHash, IpcError> {
        self.0
            .get(index as usize)
            .map(|i| i.schema)
            .ok_or(IpcError::InvalidArg)
    }
}

type Reply = Result<(usize, CapHandle), IpcError>;

/// Dispatch by kernel badge and schema together. Handlers borrow incoming
/// capabilities and transfer ownership of any returned local slot.
pub fn serve(
    interfaces: &'static [Interface],
    mut handle: impl FnMut(u64, RecvResult, &[u8], &mut [u8]) -> Reply,
) {
    let mut owner = Owner(interfaces);
    let ep = self_info().self_endpoint;
    let mut input = [0; MAX_INLINE_PAYLOAD];
    let mut output = [0; MAX_INLINE_PAYLOAD];
    let mut req = recv_raw(ep, &mut input);
    loop {
        let payload = &input[..req.payload_len as usize];
        let result = if req.error != IpcError::Ok as u32 {
            Err(IpcError::from_u32(req.error))
        } else if req.badge == OWNER_FACET_BADGE && req.schema_hash() == OWNER_FACET_SCHEMA_HASH {
            dispatch_owner_facet(
                &mut owner,
                req.method_id,
                payload,
                req.recv_cap,
                &mut output,
            )
        } else {
            let mut base = OWNER_FACET_BADGE + 1;
            let mut result = Err(IpcError::InterfaceMismatch);
            for interface in interfaces {
                if (base..base + interface.roles).contains(&req.badge)
                    && interface.schema == req.schema_hash()
                {
                    result = handle(req.badge - base, req, payload, &mut output);
                    break;
                }
                base += interface.roles;
            }
            result
        };
        if req.recv_cap != CAP_NONE {
            let _ = drop_cap(req.recv_cap);
        }
        let (_, sent) = result.unwrap_or((0, CAP_NONE));
        req = reply_recv_raw(ep, result, &output, &mut input);
        if sent != CAP_NONE {
            let _ = drop_cap(sent);
        }
    }
}
