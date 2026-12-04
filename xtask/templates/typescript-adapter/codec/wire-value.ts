// GENERATED. Do not edit by hand.
import { FlareSdkException } from '../../bridge/flareSdkException';
import { MediaSourceKind, type MediaSource } from '../../model';

export function listOfMaps(value: unknown | undefined): Array<Record<string, unknown>> {
  if (!Array.isArray(value)) {
    return [];
  }
  return value
    .filter((item) => item !== null && typeof item === 'object')
    .map((item) => item as Record<string, unknown>);
}

export function requiredListOfMaps(value: unknown | undefined, fieldName: string, context: string): Array<Record<string, unknown>> {
  if (!Array.isArray(value)) {
    throw new FlareSdkException('invalidParameter', `${context}.${fieldName} must be an array`, 'wire.decode', { field: `${context}.${fieldName}`, expected: 'array' });
  }
  return value.map((item, index) => {
    if (item === null || typeof item !== 'object' || Array.isArray(item)) {
      throw new FlareSdkException('invalidParameter', `${context}.${fieldName}[${index}] must be an object`, 'wire.decode', { field: `${context}.${fieldName}[${index}]`, expected: 'object' });
    }
    return item as Record<string, unknown>;
  });
}

export function intValue(value: unknown | undefined): number {
  if (typeof value === 'number' && Number.isFinite(value) && Number.isInteger(value) && value >= 0) {
    return value;
  }
  throw new FlareSdkException('invalidParameter', 'wire field must be an unsigned integer', 'wire.decode', { expected: 'unsigned integer' });
}

export function field(json: Record<string, unknown>, key: string): unknown {
  return json[key];
}

export function stringValue(value: unknown | undefined): string {
  if (typeof value === 'string') {
    return value;
  }
  throw new FlareSdkException('invalidParameter', 'wire field must be a string', 'wire.decode', { expected: 'string' });
}

export function requiredStringField(json: Record<string, unknown>, key: string, context: string): string {
  const value = field(json, key);
  if (typeof value !== 'string') {
    throw new Error(`${context}.${key} is required`);
  }
  return value;
}

export function requiredIntField(json: Record<string, unknown>, key: string, context: string): number {
  const value = field(json, key);
  if (value === undefined || value === null) {
    throw new Error(`${context}.${key} is required`);
  }
  if (typeof value === 'number' && Number.isFinite(value) && Number.isInteger(value) && value >= 0) {
    return value;
  }
  throw new Error(`${context}.${key} must be an unsigned integer`);
}

export function boolValue(value: unknown | undefined): boolean {
  if (typeof value === 'boolean') {
    return value;
  }
  throw new FlareSdkException('invalidParameter', 'wire field must be a boolean', 'wire.decode', { expected: 'boolean' });
}

export function requiredStringList(value: unknown | undefined, fieldName: string, context: string): string[] {
  if (!Array.isArray(value)) {
    throw new FlareSdkException('invalidParameter', `${context}.${fieldName} must be an array`, 'wire.decode', { field: `${context}.${fieldName}`, expected: 'array' });
  }
  return value.map((item, index) => {
    if (typeof item !== 'string') {
      throw new FlareSdkException('invalidParameter', `${context}.${fieldName}[${index}] must be a string`, 'wire.decode', { field: `${context}.${fieldName}[${index}]`, expected: 'string' });
    }
    return item;
  });
}

export function requiredStringMap(value: unknown | undefined, fieldName: string, context: string): Record<string, string> {
  if (value === null || typeof value !== 'object' || Array.isArray(value)) {
    throw new FlareSdkException('invalidParameter', `${context}.${fieldName} must be an object`, 'wire.decode', { field: `${context}.${fieldName}`, expected: 'object' });
  }
  const out: Record<string, string> = {};
  for (const [key, item] of Object.entries(value as Record<string, unknown>)) {
    if (typeof item !== 'string') {
      throw new FlareSdkException('invalidParameter', `${context}.${fieldName}.${key} must be a string`, 'wire.decode', { field: `${context}.${fieldName}.${key}`, expected: 'string' });
    }
    out[key] = item;
  }
  return out;
}

export function recordValue(value: unknown | undefined): Record<string, unknown> {
  if (value === undefined || value === null || typeof value !== 'object' || Array.isArray(value)) {
    return {};
  }
  return value as Record<string, unknown>;
}

export function mediaSourceFromJson(json: Record<string, unknown>): MediaSource {
  const kind = requiredStringField(json, 'kind', 'MediaSource');
  if (!(Object.values(MediaSourceKind) as string[]).includes(kind)) {
    throw new FlareSdkException('invalidParameter', 'MediaSource.kind has an unknown value', 'wire.decode', { field: 'MediaSource.kind', expected: 'MediaSourceKind' });
  }
  return { kind: kind as MediaSourceKind, value: requiredStringField(json, 'value', 'MediaSource') };
}
