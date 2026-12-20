import { value, type Value, type ValueData } from '@nexa/web';

/**
 * A JavaScript value as the value the declared Nexa type expects. `int` values
 * are `bigint` in the SDK; anything that does not fit is left for the SDK to
 * refuse.
 */
export function toValue(type: string, payload: unknown): Value {
    const data = type === 'int' && Number.isInteger(payload) ? BigInt(payload as number) : payload;
    return value(type, data as ValueData);
}
