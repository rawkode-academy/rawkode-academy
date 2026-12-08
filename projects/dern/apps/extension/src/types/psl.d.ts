declare module "psl" {
  export interface ParsedDomain {
    input: string;
    tld: string | null;
    sld: string | null;
    domain: string | null;
    subdomain: string | null;
    listed: boolean;
  }

  export function parse(input: string): ParsedDomain | { input: string; error: { code: string; message: string } };
  export function get(domain: string): string | null;
  export function isValid(domain: string): boolean;

  const pslDefault: {
    parse: typeof parse;
    get: typeof get;
    isValid: typeof isValid;
  };
  export default pslDefault;
}
