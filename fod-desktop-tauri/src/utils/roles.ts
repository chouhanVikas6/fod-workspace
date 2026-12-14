export const SYSTEM_ROLES = [
  'SUPER_ADMIN',
  'ADMIN',
  'OPERATOR',
  'COLLECTOR',
] as const;

export type SystemRole = (typeof SYSTEM_ROLES)[number];

export const ROLE_LABELS: Record<SystemRole, string> = {
  SUPER_ADMIN: 'Super Admin',
  ADMIN: 'Admin',
  OPERATOR: 'Operator',
  COLLECTOR: 'Collector',
};

export function normalizeRole(role?: string | null): SystemRole {
  const key = String(role || '')
    .trim()
    .toUpperCase()
    .replace(/[\s-]+/g, '_');

  switch (key) {
    case 'SUPER_ADMIN':
    case 'SUPERADMIN':
      return 'SUPER_ADMIN';
    case 'ADMIN':
    case 'ATC':
      return 'ADMIN';
    case 'OPERATOR':
    case 'DRIVER':
      return 'OPERATOR';
    case 'COLLECTOR':
    case 'GUEST':
    default:
      return 'COLLECTOR';
  }
}

export function formatRoleLabel(role?: string | null): string {
  return ROLE_LABELS[normalizeRole(role)];
}

export function isSuperAdminRole(role?: string | null): boolean {
  return normalizeRole(role) === 'SUPER_ADMIN';
}

export function isAdminOrAboveRole(role?: string | null): boolean {
  const r = normalizeRole(role);
  return r === 'SUPER_ADMIN' || r === 'ADMIN';
}

export function isOperatorOrCollectorRole(role?: string | null): boolean {
  const r = normalizeRole(role);
  return r === 'OPERATOR' || r === 'COLLECTOR';
}
