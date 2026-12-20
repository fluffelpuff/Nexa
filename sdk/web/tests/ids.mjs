// The IDs the VM derives from declared names (FNV-1a, 128 bit), for assertions on raw patches.
export const symbol = (domain, name) => {
    let hash = 0x6c62272e07bb014262b821756295c58dn;
    for (const byte of new TextEncoder().encode(`${domain}\0${name}`))
        hash = ((hash ^ BigInt(byte)) * 0x1000000000000000000013bn) & ((1n << 128n) - 1n);
    return hash || 1n;
};
export const component = name => symbol('host-component', name);
export const CLICK = symbol('host-component-event', 'button.click');
export const DISABLED = symbol('host-property', 'button.disabled');
