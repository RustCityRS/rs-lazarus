import { Class } from './Class';

// java.lang.Boolean
export class Boolean {
    // java.lang.Boolean.TYPE:Ljava/lang/Class;
    static readonly TYPE: Class = Class.forName('boolean');
    // java.lang.Boolean.TRUE:Ljava/lang/Boolean;
    static readonly TRUE: Boolean = new Boolean(true);
    // java.lang.Boolean.FALSE:Ljava/lang/Boolean;
    static readonly FALSE: Boolean = new Boolean(false);

    // java.lang.Boolean.value:Z
    private readonly value: boolean;

    // java.lang.Boolean.<init>(Z)V
    constructor(value: boolean = false) {
        this.value = value;
    }

    // java.lang.Boolean.booleanValue()Z
    booleanValue(): boolean {
        return this.value;
    }

    // java.lang.Boolean.parseBoolean(Ljava/lang/String;)Z
    static parseBoolean(s: string | null): boolean {
        return s !== null && s.toLowerCase() === 'true';
    }

    // java.lang.Boolean.valueOf(Z)Ljava/lang/Boolean;
    static valueOf(value: boolean): Boolean {
        return value ? Boolean.TRUE : Boolean.FALSE;
    }
}
