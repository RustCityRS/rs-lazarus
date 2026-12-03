import { ArrayList } from '../../util/ArrayList';

// java.lang.management.ManagementFactory
export class ManagementFactory {
    // java.lang.management.ManagementFactory.getGarbageCollectorMXBeans()Ljava/util/List;
    static getGarbageCollectorMXBeans(): ArrayList {
        // Browsers expose no JVM garbage collector beans.
        return new ArrayList(0);
    }
}
