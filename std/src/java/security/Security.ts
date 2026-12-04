import { Provider } from './Provider';
import { NullPointerException } from '../lang/NullPointerException';

// java.security.Security
export class Security {
    private static readonly providers = new Map<string, Provider>();

    // java.security.Security.getProvider(Ljava/lang/String;)Ljava/security/Provider;
    static getProvider(name: string | null): Provider | null {
        return name === null ? null : this.providers.get(name) ?? null;
    }

    // java.security.Security.addProvider(Ljava/security/Provider;)I
    static addProvider(provider: Provider | null): number {
        if (!provider) {
            throw new NullPointerException();
        }
        if (this.providers.has(provider.getName())) {
            return -1;
        }
        this.providers.set(provider.getName(), provider);
        return this.providers.size;
    }
}
